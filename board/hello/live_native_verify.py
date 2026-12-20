"""Replay Native Play over Live EP0 on a linked Cortex-M3 menu ELF.

Use the board Python environment with pyelftools and Unicorn, plus flac to
generate fixtures. The SD card and peripherals are in-memory models.
"""

import argparse
from dataclasses import dataclass
from pathlib import Path
import struct
import subprocess
from tempfile import TemporaryDirectory

from elftools.common.exceptions import ELFError
from elftools.elf.elffile import ELFFile
from unicorn import (
    UC_ARCH_ARM, UC_ERR_INSN_INVALID, UC_HOOK_BLOCK, UC_HOOK_CODE,
    UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE,
    UC_MEM_READ, UC_MODE_MCLASS, UC_MODE_THUMB, Uc, UcError,
)
from unicorn.arm_const import UC_ARM_REG_PC, UC_ARM_REG_SP, UC_ARM_REG_XPSR, UC_CPU_ARM_CORTEX_M3

from live_dma_verify import CAL_CLOCKS, CAL_POWER, CAL_RESETS, CRU, DMAC1, I2S1
from live_flac_verify import FLAC_ARENA, FLAC_ARENA_END, flac_fixture
from live_sd_verify import MASKED_REGS, open_sd_folders, wait_frame, wait_player_home
from live_verify import IMAGE, PAGE, PLAYER_PROFILE, TOP, Live, check, load_image
from live_wav_verify import BACK, DAC_ID, PLAY, WavBoard

CAL_GATE = CRU + 0x80
CAL_RESET = CAL_RESETS[2]
CAL_STATUS, CPU_ID = 0x500100E4, 0x500100FC
CAL_BIT = 4
HIGH, HIGH_SIZE = 0x01000000, 0xE000
HIGHRAM0_SIZE = 0x20000
GRF_INTER, HIGHRAM_RESPONSE = 0x500100C4, 0xC000
INITIAL_GRF_INTER = 0x4001
SYSTICK_CTRL, SYSTICK_LOAD, SYSTICK_VAL = 0xE000E010, 0xE000E014, 0xE000E018
SYSTICK_MASK = 0xFFFFFF
CAL_BOTTOM, CAL_TOP = HIGH + PAGE, HIGH + 3 * PAGE
DMA_ENABLE = DMAC1 + 0x3A0
IDLE_CLOCKS = (0x4020, 0x9501, 1, 1, 0x0330)
RATES = (44100, 48000, 88200, 96000)
SCENARIOS = ("handoff", "timeout", "dma-busy", "quarantine")
FRAMES = 8193
ROTATE = b"\x01" + struct.pack("<i", 1)
DIGITAL = b"NTC1\x01\x00" + bytes(54)
FOREIGN_RAM = b"occupied"


@dataclass(frozen=True)
class Mirror:
    source: int
    base: int
    end: int

    @property
    def size(self):
        return self.end - self.base

    def guards(self):
        mask = HIGHRAM0_SIZE - 1
        return (self.base - 4, self.end,
                HIGH + ((self.end - 8) & mask), HIGH + ((self.end - 4) & mask))


def linked_mirror(path):
    with path.open("rb") as source:
        symbols = ELFFile(source).get_section_by_name(".symtab")
        if symbols is None or not symbols.get_symbol_by_name("__cal_rx_base"):
            return None
        values = [symbols.get_symbol_by_name(name)[0]["st_value"] for name in
                  ("__cal_rx_source", "__cal_rx_base", "__cal_rx_end")]
        mirror = Mirror(*values)
        check(mirror.source == IMAGE and 0x01030000 <= mirror.base < mirror.end < 0x01060000
              and (mirror.base | mirror.end) % PAGE == 0, "invalid linked CAL mirror")
        return mirror


def synthesize(directory, rate, bits=24):
    """Generate several compressed frames and a one-sample final block."""
    pcm = bytearray()
    for index in range(FRAMES):
        left = (index * 913) % 65521 - 32760
        right = (index * 331) % 32749 - 16374
        if bits == 24:
            left *= 41
            right *= 53
        pcm.extend(left.to_bytes(bits // 8, "little", signed=True))
        pcm.extend(right.to_bytes(bits // 8, "little", signed=True))
    path = directory / f"{rate}-{bits}.flac"
    subprocess.run(
        ["flac", "--silent", "--no-padding", "--no-seektable", "--blocksize=4096",
         "--force-raw-format", "--endian=little", "--sign=signed", "--channels=2",
         f"--bps={bits}", f"--sample-rate={rate}", "-o", str(path), "-"],
        input=pcm, check=True,
    )
    return path


def stream_info(path):
    with path.open("rb") as source:
        header = source.read(42)
    check(len(header) == 42 and header[:4] == b"fLaC" and header[4] & 0x7f == 0
          and header[5:8] == b"\x00\x00\x22", "expected a FLAC STREAMINFO header")
    packed = int.from_bytes(header[18:26], "big")
    rate, channels, bits = packed >> 44, ((packed >> 41) & 7) + 1, ((packed >> 36) & 31) + 1
    check(rate in RATES and channels == 2 and bits in (16, 24),
          "expected native stereo PCM16 or PCM24 FLAC")
    frames = packed & ((1 << 36) - 1)
    check(0 < frames <= 0xffffffff, "expected a known 32-bit frame count")
    check(path.stat().st_size <= 65524 * 512, "FLAC exceeds the replay FAT fixture capacity")
    return rate, bits, frames


class BlockSlices:
    """Keep Unicorn's instruction counter from stopping inside a Thumb IT."""

    def __init__(self, cpu, stack):
        self.cpu = cpu
        self.stack = stack
        self.remaining = 0
        self.halfwords = 0
        self.emu_start = cpu.emu_start
        cpu.hook_add(UC_HOOK_BLOCK, self.block)
        cpu.emu_start = self.start

    def block(self, cpu, _address, size, _user):
        if self.remaining <= 0:
            cpu.emu_stop()
        self.remaining -= size // 2
        self.halfwords += size // 2

    def start(self, begin, end, *, count):
        self.remaining = count
        try:
            self.emu_start(begin, end)
        except UcError as error:
            if error.errno != UC_ERR_INSN_INVALID:
                raise
            # Unicorn 2.1.4 can restore stale IT state when translating a
            # conditional branch immediately after an IT block at a page
            # boundary. Reuse the state observed before that branch.
            pc = self.cpu.reg_read(UC_ARM_REG_PC)
            xpsr = self.cpu.reg_read(UC_ARM_REG_XPSR)
            it_mask = 0x0600fc00
            if (pc & 0x3ff or not xpsr & it_mask
                    or self.stack.boundary != (pc, xpsr & ~it_mask)
                    or not 0xd0 <= self.cpu.mem_read(pc, 2)[1] <= 0xdd):
                raise
            self.cpu.reg_write(UC_ARM_REG_XPSR, xpsr & ~it_mask)
            self.cpu.ctl_remove_cache(pc, pc + 2)
            self.emu_start(pc | 1, end)


class Stack:
    def __init__(self, cpu, bottom, top, phase):
        self.bottom, self.top = bottom, top
        self.phase = phase
        self.thread_stack = None
        self.minimum = {}
        self.bounds = {}
        self.boundary = None
        cpu.hook_add(UC_HOOK_CODE, self.check_sp)

    def check_sp(self, cpu, pc, _size, _user):
        sp = cpu.reg_read(UC_ARM_REG_SP)
        phase = self.phase()
        bottom, top = self.bottom, self.top
        if self.thread_stack is not None:
            name, bottom, top = self.thread_stack(cpu, sp)
            phase = f"{name} {phase}"
        self.bounds[phase] = bottom, top
        self.minimum[phase] = min(sp, self.minimum.get(phase, top))
        if not bottom <= sp <= top:
            raise ValueError(f"{phase}: SP {sp:#010x} outside "
                             f"{bottom:#010x}..{top:#010x} at {pc:#010x}")
        if pc & 0x3ff == 0:
            self.boundary = pc, cpu.reg_read(UC_ARM_REG_XPSR)

    def report(self):
        return ", ".join(
            f"{phase}={top - self.minimum[phase]}/{top - bottom} bytes"
            for phase, (bottom, top) in self.bounds.items()
        )


class Cal:
    """Execute the linked CAL reset vector against a coherent RAM snapshot."""

    def __init__(self, image, arm, mirror=None):
        code, _, _ = image
        self.cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
        self.cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
        self.cpu.mem_map(IMAGE, (len(code) + PAGE - 1) // PAGE * PAGE)
        self.cpu.mem_write(IMAGE, bytes(arm.mem_read(IMAGE, len(code))))
        if mirror is not None:
            staged = bytes(arm.mem_read(mirror.base, mirror.size))
            running = bytes(arm.mem_read(mirror.source, mirror.size))
            check(staged == running, "CAL mirror differs from running Core A RX")
            self.cpu.mem_map(mirror.base, mirror.size)
            self.cpu.mem_write(mirror.base, staged)
            self.cpu.hook_add(UC_HOOK_BLOCK, self.check_pc, user_data=mirror)
        self.cpu.mem_map(0, PAGE)
        self.cpu.mem_write(0, bytes(arm.mem_read(HIGH, PAGE)))
        self.cpu.mem_map(HIGH, HIGH_SIZE)
        self.cpu.mem_map(CPU_ID & -PAGE, PAGE)
        self.cpu.mem_map(SYSTICK_CTRL & -PAGE, PAGE)
        self.systick = {SYSTICK_CTRL: 0, SYSTICK_LOAD: 0}
        self.systick_origin = 0
        self.cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, self.systick_access,
                          begin=SYSTICK_CTRL, end=SYSTICK_VAL)
        self.cpu.mem_write(CPU_ID, struct.pack("<I", 1))
        sp, self.entry, fault = struct.unpack("<III", arm.mem_read(HIGH, 12))
        self.fault = fault & ~1
        check(sp == CAL_TOP and self.entry & 1 and fault & 1, "invalid staged CAL vectors")
        self.cpu.reg_write(UC_ARM_REG_SP, sp)
        self.stack = Stack(self.cpu, CAL_BOTTOM, CAL_TOP, lambda: "CAL")
        self.slices = BlockSlices(self.cpu, self.stack)

    def check_pc(self, _cpu, pc, size, mirror):
        check(mirror.base <= pc and pc + size <= mirror.end,
              f"CAL fetched unmirrored code at {pc:#010x}")

    def systick_access(self, cpu, kind, address, size, value, _user):
        # Nominal progress for telemetry only. Thumb halfwords are not cycles.
        check(size == 4, "non-word CAL SysTick access")
        ticks = self.slices.halfwords
        if kind == UC_MEM_READ:
            if address == SYSTICK_VAL:
                value = 0
                if self.systick[SYSTICK_CTRL] & 1:
                    reload = self.systick[SYSTICK_LOAD]
                    value = (self.systick_origin - ticks) % (reload + 1)
            else:
                value = self.systick[address]
            cpu.mem_write(address, struct.pack("<I", value))
        elif address == SYSTICK_VAL:
            self.systick_origin = ticks
        elif address == SYSTICK_LOAD:
            self.systick[address] = value & SYSTICK_MASK
        else:
            check(value in (0, 5), f"unexpected CAL SysTick control {value:#x}")
            self.systick[address] = value

    def run(self, arm):
        self.cpu.mem_write(HIGH, bytes(arm.mem_read(HIGH, HIGH_SIZE)))
        self.cpu.emu_start(self.entry, self.fault, count=2048)
        pc = self.cpu.reg_read(UC_ARM_REG_PC)
        check(pc != self.fault, "CAL entered its fault handler")
        self.entry = pc | 1
        arm.mem_write(HIGH, bytes(self.cpu.mem_read(HIGH, HIGH_SIZE)))


class NativeBoard(WavBoard):
    def __init__(self, image, path, scenario, mirror=None):
        super().__init__(image)
        self.image = image
        self.mirror = mirror
        self.scenario = scenario
        self.phase = "reset"
        self.stack = Stack(self.cpu, TOP - PAGE, TOP, lambda: self.phase)
        BlockSlices(self.cpu, self.stack)
        self.cpu.mem_map(FLAC_ARENA, FLAC_ARENA_END - FLAC_ARENA)
        for base, size in ((HIGH, HIGHRAM0_SIZE), (DMAC1, PAGE)):
            self.cpu.mem_map(base, size)
        if mirror is not None:
            self.cpu.mem_map(mirror.base - PAGE, mirror.size + 2 * PAGE)
            for index, address in enumerate(mirror.guards(), 1):
                self.cpu.mem_write(address, struct.pack("<I", index * 0x11111111))
            # Retained, nonzero SRAM is normal after a reset. Separately
            # simulate an active writer between the two admission scans.
            self.cpu.mem_write(mirror.base + 256, FOREIGN_RAM)
            if scenario == "occupied":
                def change_ram(cpu, *_):
                    cpu.mem_write(mirror.base + 256, b"changing")
                self.cpu.hook_add(UC_HOOK_MEM_READ, change_ram,
                                  begin=mirror.end - 4, end=mirror.end - 1)
        self.sd.disk, _ = flac_fixture(path)
        self.regs = dict(zip(CAL_CLOCKS, IDLE_CLOCKS))
        self.regs.update({CRU + 0x18: 0x0100, CAL_GATE: CAL_BIT,
                          CAL_RESET: 0 if scenario == "handoff" else CAL_BIT})
        self.regs.update(dict.fromkeys((*CAL_POWER, CPU_ID, CAL_STATUS), 0))
        if mirror is not None:
            self.regs[GRF_INTER] = INITIAL_GRF_INTER
        self.cal = None
        self.releases = 0
        self.retires = 0
        self.clock_rates = []
        self.native = False

    def access(self, cpu, kind, address, size, value, user):
        if not self.native:
            return super().access(cpu, kind, address, size, value, user)
        reading = kind == UC_MEM_READ
        if HIGH <= address < HIGH + HIGH_SIZE:
            # The generic Live MMIO hook starts above SYSRAM1 and never sees HIGHRAM.
            return
        if address in MASKED_REGS:
            if (reading or (value >> 16) & MASKED_REGS[address]) and address not in (
                    CRU + 0x84, CRU + 0xC4, CRU + 0x98, CRU + 0xA4):
                return super().access(cpu, kind, address, size, value, user)
        if CRU <= address < CRU + PAGE:
            old = self.regs.get(address, self.sd.regs.get(address, 0))
            if reading:
                if address == CAL_GATE and self.phase == "Play":
                    self.phase = "preflight"
                value = old
            else:
                mask = value >> 16
                if address == CRU + 0x54:
                    self.regs[address] = value
                    return
                if address in MASKED_REGS:
                    sd_mask = mask & MASKED_REGS[address]
                    if sd_mask:
                        self.sd.write(address, (sd_mask << 16) | (value & sd_mask))
                new = (old & ~mask) | (value & mask)
                if (self.scenario == "quarantine" and address == CAL_GATE
                        and self.retires and new & CAL_BIT):
                    new &= ~CAL_BIT  # CAL gate restoration cannot be confirmed.
                self.regs[address] = new
                if address == CRU + 4:
                    if self.mirror is not None:
                        check(self.regs[GRF_INTER] & HIGHRAM_RESPONSE == HIGHRAM_RESPONSE,
                              "HIGHRAM response cycles missing during APLL transition")
                    self.clock_rates.append(new)
                if address == CAL_GATE and old & CAL_BIT and not new & CAL_BIT:
                    self.phase = "CAL arm"
                if address == CAL_RESET and (old ^ new) & CAL_BIT:
                    if new & CAL_BIT:
                        self.retires += 1
                        self.phase = "cleanup"
                    else:
                        self.releases += 1
                        if self.scenario in ("dma-busy", "quarantine"):
                            self.cal = Cal(self.image, cpu, self.mirror)
                        self.phase = "CAL ready wait"
                return
        elif address == GRF_INTER and self.mirror is not None and not reading:
            mask = value >> 16
            check(mask == HIGHRAM_RESPONSE, f"unexpected HIGHRAM response mask {mask:#x}")
            if value & mask != mask:
                check(self.regs[CAL_RESET] & CAL_BIT and self.regs[CRU + 4] == 0x9501,
                      "HIGHRAM timing restored before CAL reset and idle APLL")
            self.regs[address] = (self.regs[address] & ~mask) | (value & mask)
            return
        elif address in self.regs or I2S1 <= address < I2S1 + PAGE or DMAC1 <= address < DMAC1 + PAGE:
            if reading:
                if address == CAL_STATUS and self.cal is not None and not self.regs[CAL_RESET] & CAL_BIT:
                    self.cal.run(cpu)
                if (address == DMA_ENABLE and self.scenario in ("dma-busy", "quarantine")
                        and self.releases > self.retires):
                    self.phase = "DMA attach"
                    value = 1  # External busy channel appeared after quiet preflight.
                else:
                    value = self.regs.get(address, 0)
            else:
                self.regs[address] = value
                return
        elif address in (0x40170000, 0x40170004, 0x40170050, 0x50030000, 0x50030004,
                         0x50010020, 0x50010040) and reading:
            value = 0
        else:
            return super().access(cpu, kind, address, size, value, user)
        cpu.mem_write(address, struct.pack("<I", value))


def status(live):
    data = live.exchange(0x14, 0x94)
    check(data[:4] == b"NTV1", f"wrong native status header: {data[:4]!r}")
    return struct.unpack_from("<14I", data, 4)


def replay(image, path, scenario, mirror=None):
    rate, bits, frames = stream_info(path)
    board = NativeBoard(image, path, scenario, mirror)
    board.wait(lambda: board.menu_started, "linked ARM Reset", steps=1, instructions=16_000_000)
    board.phase = "USB and browse"
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID, audio=True)
    check(status(live) == (0,) * 14, "initial NTV1 status is not idle")
    check(live.exchange(0x15, 0x95, b"\xff") == DIGITAL, "boot is not digital-only")
    check(live.exchange(0x15, 0x95, b"\x00") == b"NTC1\x00\x00" + bytes(54),
          "idle mode did not change to audible")
    check(live.exchange(0x15, 0x95, b"\x01") == DIGITAL, "failed to restore digital-only mode")
    wait_player_home(live, grouped=True)
    open_sd_folders(live)
    wait_frame(live, "PULSE.FLAC in Folders",
               lambda frame: frame.library("PULSE") and frame.text(2, 25, "FLAC"))

    board.phase = "Play"
    board.native = True
    before = len(board.sd.sectors)
    live.input(PLAY)
    board.wait(lambda: board.phase != "Play", "native preflight entry", steps=2048, instructions=4096)
    for _ in range(32):
        result = status(live)
        if result[0] in (4, 5, 6):
            break
    fault, detail = {"handoff": (3, 0), "occupied": (8, 16), "timeout": (8, 15),
                     "dma-busy": (9, 0), "quarantine": (9, 0)}[scenario]
    quarantined = scenario == "quarantine"
    check(result[:5] == (6 if quarantined else 5, rate, 0, frames, fault)
          and result[9] == (12 if quarantined else 0)
          and result[13] == detail, f"{rate}/{bits} {scenario}: unexpected NTV1 {result}")
    check(len(board.sd.sectors) > before, "Play did not read SD metadata")
    expected_releases = int(scenario not in ("handoff", "occupied"))
    check(board.releases == board.retires == expected_releases, "CAL reset sequence mismatch")
    clocks = (0x4020, 0x9441, 1, 1, 0x0333) if quarantined else IDLE_CLOCKS
    check(tuple(board.regs[address] for address in CAL_CLOCKS) == clocks,
          "unexpected APLL after CAL cleanup")
    if mirror is not None:
        expected_grf = (INITIAL_GRF_INTER | HIGHRAM_RESPONSE) if quarantined else INITIAL_GRF_INTER
        check(board.regs[GRF_INTER] == expected_grf, "unexpected HIGHRAM response-cycle state")
        for index, address in enumerate(mirror.guards(), 1):
            check(board.cpu.mem_read(address, 4) == struct.pack("<I", index * 0x11111111),
                  f"CAL guard changed at {address:#010x}")
    if scenario == "occupied":
        expected = bytes(256) + b"changing" + bytes(mirror.size - 264)
        check(board.cpu.mem_read(mirror.base, mirror.size) == expected,
              "occupied CAL mirror was written")
        check(not board.clock_rates, "occupied CAL mirror changed the APLL")
    if expected_releases:
        transitions = [0x9441] if quarantined else [0x9441, 0x9501]
        check(board.clock_rates == transitions and bool(board.regs[CAL_GATE] & CAL_BIT) != quarantined,
              "unexpected playback APLL transitions or CAL gate")
    if scenario in ("dma-busy", "quarantine"):
        check(board.cal is not None and board.cal.stack.minimum and result[12] == 3,
              "linked CAL startup or DMA error detail missing")

    board.phase = "USB during quarantine" if quarantined else "USB after error"
    if quarantined:
        busy = b"NTC1\x01\x01" + bytes(54)
        check(live.exchange(0x15, 0x95, b"\x00") == busy,
              "quarantined owner accepted an output mode change")
        live.input(PLAY)
    live.input(ROTATE)
    check(status(live) == result, "Rotate lost the terminal report")
    live.input(BACK)
    check(status(live) == result and live.exchange(0x15, 0x95, b"\xff") == DIGITAL,
          "Back or EP0 polling lost the native result")
    check(not board.sd.fifo and not board.sd.raw and not board.reset_writes,
          "pending SD transfer or unexpected system reset")
    watermark = len(board.cpu.mem_read(TOP - PAGE, PAGE).lstrip(b"\xa5"))
    check(0 < watermark < PAGE, f"A stack watermark exhausted: {watermark}/{PAGE}")
    cal_stack = f", {board.cal.stack.report()}" if board.cal is not None else ""
    print(f"{rate} Hz/{bits}-bit {scenario}: NTV1 fault={fault}, detail={result[13]}, "
          f"DMA detail={result[12]}, A watermark={watermark}/{PAGE}, "
          f"{board.stack.report()}{cal_stack}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("--profile", default=PLAYER_PROFILE)
    parser.add_argument("--flac", type=Path, action="append", help="override the synthetic fixtures")
    parser.add_argument("--bits", type=int, choices=(16, 24), default=24,
                        help="synthetic fixture depth (16 requires an audio-engine ELF)")
    parser.add_argument("--scenario", choices=SCENARIOS + ("occupied",), action="append")
    args = parser.parse_args()
    image = load_image(args.elf, profile=args.profile)
    mirror = linked_mirror(args.elf)
    scenarios = args.scenario or SCENARIOS + (("occupied",) if mirror is not None else ())
    if "occupied" in scenarios and mirror is None:
        parser.error("the occupied scenario requires a CAL RX mirror")
    with TemporaryDirectory() as temp:
        paths = args.flac or [synthesize(Path(temp), rate, args.bits) for rate in RATES]
        for path in paths:
            for scenario in scenarios:
                replay(image, path, scenario, mirror)


if __name__ == "__main__":
    try:
        main()
    except (ELFError, OSError, ValueError, UcError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"verification failed: {error}") from error
