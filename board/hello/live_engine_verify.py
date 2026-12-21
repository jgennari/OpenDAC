"""Verify local playback admission and failure recovery on a packaged audio-engine ELF."""

import argparse
from hashlib import sha256
from pathlib import Path
import re
import struct
import subprocess
from tempfile import TemporaryDirectory
from unittest.mock import patch

from elftools.common.exceptions import ELFError
from elftools.elf.elffile import ELFFile
from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_MEM_READ, UcError
from unicorn.arm_const import (
    UC_ARM_REG_CONTROL, UC_ARM_REG_IPSR, UC_ARM_REG_MSP, UC_ARM_REG_PC, UC_ARM_REG_PRIMASK,
    UC_ARM_REG_SP, UC_ARM_REG_XPSR,
)

from live_dma_verify import CAL_CLOCKS, CAL_POWER, CRU, I2S1
from live_mp3_verify import FIXTURES, mp3_disk
import live_native_verify as native
from live_native_verify import (
    CAL_BIT, CAL_GATE, CAL_RESET, DIGITAL, DMA_ENABLE, GRF_INTER, IDLE_CLOCKS,
    INITIAL_GRF_INTER, ROTATE, NativeBoard, linked_mirror, replay, status, stream_info, synthesize,
)
from live_sd_verify import (
    BLKSIZ, BYTCNT, CMDARG, CMD_DONE, CTRL, DTO, PWREN, READ_SINGLE, RESET, RX_REQUEST, SD, WAV_LBA,
    SdRegisters,
)
from live_sd_verify import library_rows, open_sd_folders, wait_frame, wait_player_home
from live_verify import IMAGE, Live, PAGE, PLAYER_PROFILE, TOP, check, load_image
from live_wav_verify import BACK, DAC_ID, PLAY, RATE as WAV_RATE, WAV_FRAMES, WavBoard, wav_fixture

# The model starts with these inherited route words. In particular, the
# saved divider is nonzero so clearing it during cleanup fails the check.
ROUTE_GATES = CRU + 0x84
SAVED_ROUTE = {
    CRU + 0x20: 0x0202,
    CRU + 0x54: 0x0003000D,
    ROUTE_GATES: 0,
    I2S1: 0x1F,
    I2S1 + 8: 0x071F1F,
}
MP3_FILE = FIXTURES / "mp3-pulse.mp3"
MP3_RATE = 44_100
# ICTR, NVIC enable/pending and ICSR are reset and only read during refusal.
IRQ_ADMISSION_REGS = (0xE000E004, 0xE000E100, 0xE000E200, 0xE000ED04)


def engine_thread_bounds(elf):
    with elf.open("rb") as source:
        symbols = ELFFile(source).get_section_by_name(".symtab")
        if symbols is None or not symbols.get_symbol_by_name("ENGINE_IRQ"):
            return None
        names = ("__engine_psp_floor", "__engine_psp_top")
        bounds = [symbols.get_symbol_by_name(name) for name in names]
        check(all(bounds), "IRQ engine is missing linked PSP bounds")
        floor, top = (symbol[0]["st_value"] for symbol in bounds)
        check((floor, top) == (0x03008000, 0x0300a000), "unexpected IRQ engine PSP reservation")
        return floor, top


class EngineStacks:
    def __init__(self, *args, thread_bounds=None, **kwargs):
        self.engine_thread_bounds = thread_bounds
        self.engine_psp_selected = False
        super().__init__(*args, **kwargs)
        if thread_bounds is not None:
            floor, top = thread_bounds
            self.cpu.mem_map(floor, top - floor)

    def engine_stack_bounds(self, cpu, sp):
        if self.engine_thread_bounds is not None:
            floor, top = self.engine_thread_bounds
            if not self.engine_psp_selected and sp == top:
                check(cpu.reg_read(UC_ARM_REG_CONTROL) == 2
                      and cpu.reg_read(UC_ARM_REG_IPSR) == 0
                      and cpu.reg_read(UC_ARM_REG_MSP) == TOP,
                      "Reset did not enter privileged Thread mode on PSP")
                self.engine_psp_selected = True
            if self.engine_psp_selected:
                return "PSP", floor, top
        return "MSP", TOP - PAGE, TOP

    def guard_stack(self, cpu, address, size, user):
        if self.engine_thread_bounds is None:
            return super().guard_stack(cpu, address, size, user)
        sp = cpu.reg_read(UC_ARM_REG_SP)
        name, floor, top = self.engine_stack_bounds(cpu, sp)
        check(floor <= sp <= top, f"SP {sp:#x} outside {name} at {address:#x}")

    def verify_stack(self, live=None):
        def paint(floor, top):
            stack = self.cpu.mem_read(floor, top - floor)
            used = len(stack.lstrip(b"\xa5"))
            check(used < len(stack), f"stack paint floor overwritten at {floor:#x}")
            return used

        msp = paint(TOP - PAGE, TOP)
        if self.engine_thread_bounds is None:
            check(msp > 0, "missing Core A stack watermark")
            if live is not None:
                ordinary = live.exchange(17, 0x91)
                check(ordinary[:4] == b"SD01" and 0 < struct.unpack_from("<I", ordinary, 56)[0] < PAGE,
                      "invalid legacy SD01 stack watermark")
            return f"Core A watermark={msp}/{PAGE} B"

        floor, top = self.engine_thread_bounds
        psp = paint(floor, top)
        check(self.engine_psp_selected and psp > 0
              and psp <= top - floor - 32
              and self.cpu.reg_read(UC_ARM_REG_CONTROL) == 2
              and self.cpu.reg_read(UC_ARM_REG_IPSR) == 0
              and self.cpu.reg_read(UC_ARM_REG_PRIMASK) == 1
              and self.cpu.reg_read(UC_ARM_REG_MSP) == TOP and msp == 0,
              "split-stack replay lost stack paint or changed Thread/IRQ state")
        if live is not None:
            ordinary = live.exchange(17, 0x91)
            split = live.exchange(17, 0x91, b"\x01")
            reported_msp, reported_psp = struct.unpack_from("<II", split, 52)
            check(ordinary[:4] == split[:4] == b"SD01" and reported_msp == msp
                  and psp <= reported_psp < top - floor
                  and psp <= struct.unpack_from("<I", ordinary, 56)[0] < top - floor,
                  "invalid split-stack SD01 watermark")
        return f"MSP watermark={msp}/{PAGE} B, PSP watermark={psp}/{top - floor} B"


class EngineBootBoard(EngineStacks, WavBoard):
    pass


class EngineSd(SdRegisters):
    def __init__(self, startup):
        super().__init__()
        self.disk = startup.disk
        self.regs.update(startup.regs)

    def command(self, value):
        # Native source reads switch from /2 to a 24 MHz divider bypass.
        if value != READ_SINGLE or self.clock_updates[-1:] != [(1, 0)]:
            return super().command(value)
        check(self.clock_updates[-3:] == [(0, 1), (0, 0), (1, 0)]
              and self.card_clock_hz() == 24_000_000 and self.regs.get(PWREN) == 1,
              "invalid native SD clock transition")
        check(not self.fifo and not self.raw and self.regs.get(BLKSIZ) == self.regs.get(BYTCNT) == 512,
              "native CMD17 with pending state or invalid sector size")
        lba = self.regs[CMDARG]
        check(lba in self.disk, f"native CMD17 outside the fixture at LBA {lba}")
        self.sectors.append(lba)
        self.fifo.extend(struct.unpack("<128I", self.disk[lba]))
        self.response = (0x900, 0, 0, 0)
        self.commands.append(value & 63)
        self.raw |= CMD_DONE | DTO | RX_REQUEST

    def reset_transfer(self):
        self.fifo.clear()
        self.raw = 0

    def write(self, address, value):
        super().write(address, value)
        if address == RESET and value == 0x00020002:
            # Checked retirement cancels active CMD17 via CRU reset.
            self.reset_transfer()
        if address == CTRL:
            # Back can reopen a library after native teardown. Accept a new
            # identification sequence only after a powered-down host reset.
            check(self.regs.get(PWREN) == 0 and not self.fifo and not self.raw,
                  "SD host reset with power or transfer still active")
            self.commands.clear()
            self.clock_updates.clear()
            self.response = (0,) * 4
            self.regs = {reg: bits for reg, bits in self.regs.items()
                         if not SD <= reg < SD + PAGE}


class EngineBoard(EngineStacks, NativeBoard):
    def __init__(self, image, path, scenario, mirror, *, thread_bounds=None):
        super().__init__(image, path, scenario, mirror, thread_bounds=thread_bounds)
        if thread_bounds is not None:
            self.stack.thread_stack = self.engine_stack_bounds
        self.sd = EngineSd(self.sd)
        # Unicorn 2.1.4 leaves stale Thumb IT state in its translated block
        # after the hooked PMU reads in ITTTT EQ. End that translation before
        # the next IT instruction so execution resumes with architectural
        # state. Identify the linked sequence by its opcodes and PMU literal.
        code = image[0]
        for match in re.finditer(rb"\x01\xbf.\x48\x01\x68.\x91\x40\x68\x04\xbf",
                                 code, re.DOTALL):
            load = match.start() + 2
            literal = ((load + 4) & ~3) + code[load] * 4
            if code[literal:literal + 4] == struct.pack("<I", CAL_POWER[0]):
                successor = IMAGE + match.end() - 2
                self.cpu.hook_add(UC_HOOK_CODE, self.end_stale_translation,
                                  begin=successor, end=successor)

    def access(self, cpu, kind, address, size, value, user):
        if self.engine_thread_bounds is not None and address in IRQ_ADMISSION_REGS:
            check(kind == UC_MEM_READ and size == 4 and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1,
                  f"unexpected IRQ admission access at {address:#x}")
            cpu.mem_write(address, bytes(4))
            return
        super().access(cpu, kind, address, size, value, user)

    def end_stale_translation(self, cpu, address, _size, _user):
        if cpu.reg_read(UC_ARM_REG_XPSR) & 0x0600FC00:
            cpu.emu_stop()
            check(cpu.reg_read(UC_ARM_REG_PC) == address, "unexpected IT boundary PC")


class AdmissionBoard(EngineBoard):
    def __init__(self, image, mirror, *, wav, thread_bounds=None):
        super().__init__(image, FIXTURES / "stereo-44k1-24.flac",
                         "wav-busy" if wav else "dma-busy", mirror, thread_bounds=thread_bounds)
        self.sd.disk = wav_fixture() if wav else mp3_disk(MP3_FILE)[0]
        self.regs.update(SAVED_ROUTE)
        self.wav = wav
        self.fault_armed = False
        self.attach_attempts = 0
        self.transport_writes = []
        if wav:
            self.cpu.hook_add(
                UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, self.reject_mirror_access,
                begin=mirror.base, end=mirror.end - 1,
            )

    def reject_mirror_access(self, _cpu, _kind, address, _size, _value, _user):
        raise ValueError(f"WAV touched the Core B RX mirror at {address:#010x}")

    def access(self, cpu, kind, address, size, value, user):
        if self.native:
            if kind != UC_MEM_READ and address in (DMA_ENABLE, I2S1 + 0x1C):
                self.transport_writes.append((address, value))
            if (self.wav and self.fault_armed and kind == UC_MEM_READ
                    and address == DMA_ENABLE and self.regs[CRU + 4] == 0x9441
                    and self.regs[I2S1] == 0x401F):
                # The DMA port becomes busy only after quiet preflight and
                # route programming. The foreign owner is gone by cleanup.
                self.fault_armed = False
                self.attach_attempts += 1
                cpu.mem_write(address, struct.pack("<I", 1))
                return
        super().access(cpu, kind, address, size, value, user)


def browse(board, name, extension, *, check_output_modes=False, boot_mode=DIGITAL,
           before_browse=None):
    board.wait(lambda: board.menu_started, "linked ARM Reset", steps=1, instructions=16_000_000)
    board.phase = "USB and browse"
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID, audio=True)
    check(status(live) == (0,) * 14, "initial NTV1 status is not idle")
    check(live.exchange(0x15, 0x95, b"\xff") == boot_mode, "unexpected boot output mode")
    if check_output_modes:
        check(live.exchange(0x15, 0x95, b"\x00") == b"NTC1\x00\x00" + bytes(54),
              "idle mode did not change to audible")
        check(live.exchange(0x15, 0x95, b"\x01") == DIGITAL, "failed to restore digital-only mode")
    wait_player_home(live, grouped=True)
    if before_browse is not None:
        before_browse(live)
        wait_player_home(live, grouped=True)
    open_sd_folders(live)
    wait_frame(live, f"{name}.{extension} in Folders",
               lambda frame: library_rows(frame, (name,)))
    board.native = True
    return live


def verify_dma_refusal(board, live, *, rate, frames, launches):
    expected = (5, rate, 0, frames, 9)
    board.phase = "Play"
    before = len(board.sd.sectors)
    board.fault_armed = board.wav
    live.input(PLAY)
    board.wait(lambda: board.phase != "Play", "native preflight entry",
               steps=2048, instructions=4096)
    for _ in range(32):
        result = status(live)
        if result[0] in (4, 5, 6):
            break
    check(result[:5] == expected and result[5:7] == (0, 0)
          and result[9] == 0 and result[12:] == (3, 0), f"unexpected NTV1 {result}")
    check(any(lba >= WAV_LBA for lba in board.sd.sectors[before:]),
          "Play did not read track sectors")
    check(board.releases == board.retires == launches, "unexpected Core B reset sequence")
    check(board.attach_attempts == int(board.wav), "expected exactly one injected attach conflict")
    check(not board.transport_writes, "DMA or I²S serializer changed despite attach conflict")
    check(board.clock_rates == [0x9441, 0x9501], "wrong APLL transition sequence")
    check(tuple(board.regs[address] for address in CAL_CLOCKS) == IDLE_CLOCKS
          and board.regs[GRF_INTER] == INITIAL_GRF_INTER, "idle clock state not restored")
    restored = {address: board.regs[address] for address in SAVED_ROUTE}
    restored[ROUTE_GATES] &= 0xF  # The same CRU word also contains SD clock gates.
    check(restored == SAVED_ROUTE, f"I²S1 route not restored: {restored!r}")
    check(board.regs[CAL_GATE] & CAL_BIT and board.regs[CAL_RESET] & CAL_BIT,
          "Core B is not reset and gated")
    if launches:
        check(board.cal is not None and board.cal.stack.minimum,
              "linked Core B did not execute")
    for index, address in enumerate(board.mirror.guards(), 1):
        check(board.cpu.mem_read(address, 4) == struct.pack("<I", index * 0x11111111),
              f"Core B guard changed at {address:#010x}")

    live.input(ROTATE)
    check(status(live) == result, "Rotate discarded the terminal report")
    live.input(BACK)
    check(status(live) == result and live.exchange(0x15, 0x95, b"\xff") == DIGITAL,
          "Back discarded the terminal report or left output busy")
    check(not board.sd.fifo and not board.sd.raw and not board.reset_writes,
          "pending SD transfer or unexpected system reset")
    watermark = board.verify_stack(live)
    print(f"{rate} Hz DMA attach refusal: NTV1={result}, Core B launches={launches}, "
          f"{watermark}", flush=True)


def replay_split_flac(image, path, scenario, mirror, thread_bounds):
    rate, bits, frames = stream_info(path)
    board = EngineBoard(image, path, scenario, mirror, thread_bounds=thread_bounds)
    live = browse(board, "PULSE", "FLAC", check_output_modes=True)

    board.phase = "Play"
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
        expected_grf = (INITIAL_GRF_INTER | native.HIGHRAM_RESPONSE) if quarantined else INITIAL_GRF_INTER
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
    watermark = board.verify_stack(None if quarantined else live)
    cal_stack = f", {board.cal.stack.report()}" if board.cal is not None else ""
    print(f"{rate} Hz/{bits}-bit {scenario}: NTV1 fault={fault}, detail={result[13]}, "
          f"DMA detail={result[12]}, {watermark}, "
          f"{board.stack.report()}{cal_stack}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("--case", action="append", choices=("flac16", "flac24", "wav", "mp3"))
    parser.add_argument("--flac24", type=Path, help="use an external stereo native-rate FLAC24")
    args = parser.parse_args()
    cases = args.case or ("flac16", "flac24", "wav", "mp3")
    if args.flac24 is not None and "flac24" not in cases:
        parser.error("--flac24 requires the flac24 case")
    mirror = linked_mirror(args.elf)
    check(mirror is not None, "expected a linked Core B RX mirror")
    image = load_image(args.elf, profile=PLAYER_PROFILE)
    print(f"Replay ELF SHA-256 {sha256(args.elf.read_bytes()).hexdigest()}", flush=True)

    thread_bounds = engine_thread_bounds(args.elf)

    def verify_flac(path, scenario):
        if thread_bounds is None:
            replay(image, path, scenario, mirror)
        else:
            replay_split_flac(image, path, scenario, mirror, thread_bounds)

    with TemporaryDirectory() as temp, patch.object(native, "NativeBoard", EngineBoard):
        directory = Path(temp)
        for case in cases:
            if case == "flac16":
                path = synthesize(directory, 44_100, 16)
                for scenario in ("handoff", "dma-busy"):
                    verify_flac(path, scenario)
            elif case == "flac24":
                path = args.flac24 or synthesize(directory, 96_000, 24)
                check(stream_info(path)[1] == 24, "--flac24 needs a 24-bit source")
                for scenario in ("occupied", "dma-busy", "quarantine"):
                    verify_flac(path, scenario)
            elif case == "wav":
                board = AdmissionBoard(image, mirror, wav=True, thread_bounds=thread_bounds)
                verify_dma_refusal(board, browse(board, "TEST", "WAV"),
                                   rate=WAV_RATE, frames=WAV_FRAMES, launches=0)
            elif case == "mp3":
                board = AdmissionBoard(image, mirror, wav=False, thread_bounds=thread_bounds)
                verify_dma_refusal(board, browse(board, "PULSE", "MP3"),
                                   rate=MP3_RATE, frames=27_342, launches=1)


if __name__ == "__main__":
    try:
        main()
    except (ELFError, OSError, ValueError, UcError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"verification failed: {error}") from error
