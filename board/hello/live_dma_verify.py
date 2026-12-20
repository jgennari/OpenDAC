"""Verify the 64 KiB Live DMA snapshots and opt-in CAL handshake in Unicorn."""

import argparse
from pathlib import Path
import struct
import subprocess
import sys

from elftools.common.exceptions import ELFError
from elftools.elf.elffile import ELFFile
from unicorn import (
    UC_ARCH_ARM, UC_MODE_MCLASS, UC_MODE_THUMB, Uc,
    UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_MEM_READ,
    UC_PROT_READ, UC_PROT_WRITE,
)
from unicorn.arm_const import UC_ARM_REG_PRIMASK, UC_ARM_REG_SP, UC_CPU_ARM_CORTEX_M3

from live_buffer_verify import mirror
from live_rx_verify import AUDIO_MMIO
from live_size_verify import ENTRY, RAM, checksum
from live_verify import (
    CURRENT, GPIO2, IMAGE, PAGE, REVERSE_BITS, TOP, VTOR,
    Board, Live, check, load_image, reference, verify_loader,
)

CRU = 0x40180000
I2S1 = 0x40030000
DMAC1 = 0x60000000
CH5 = 32
BANK = DMAC1 + 5 * 0x58
CONFIG = DMAC1 + 0x398
ENABLE = DMAC1 + 0x3A0
RAW_TFR = DMAC1 + 0x2C0
RAW_ERR = DMAC1 + 0x2E0
FIFO = I2S1 + 12
DMACR = I2S1 + 16
INTSR = I2S1 + 24
XFER = I2S1 + 28
CLR = I2S1 + 32
RAW_BLOCK = RAW_TFR + 8
CTL = 0x00909125
LINK = 3 << 27
CRU_REGS = tuple(CRU + offset for offset in (0x84, 0x9C, 0xA0, 0xC0, 0xC4))
NVIC0 = (0xE000E100, 0xE000E200, 0xE000E300)
NVIC1 = tuple(address + 4 for address in NVIC0)
ICSR = 0xE000ED04
I2S_REGS = tuple(I2S1 + offset for offset in (0x10, 0x14, 0x18, 0x1C))
DMA_REGS = tuple(DMAC1 + offset for offset in
                 (0x398, 0x3A0, 0x2C0, 0x2C8, 0x2D0, 0x2D8, 0x2E0,
                  0x310, 0x318, 0x320, 0x328, 0x330, 0x360))
DMA_GUARDS = {CRU + 0x9C: 1 << 13, CRU + 0xC4: 1}
I2S_GUARDS = {CRU + 0xA0: 1 << 2, CRU + 0xC0: 1 << 4}
CAL_CLOCKS = tuple(CRU + offset for offset in (0, 4, 8, 0x10, 0x14))
CAL_GATES = tuple(CRU + offset for offset in (0x80, 0x8C, 0x90, 0x94, 0x98, 0x9C, 0xA0, 0xA4))
CAL_RESETS = (CRU + 0xC4, CRU + 0xC8, CRU + 0xCC)
CAL_POWER = (0x5002000C, 0x50020010)
CAL_CORE = (0x500100FC, 0x500100E4)
MENU_WRITES = {
    (CRU + 0x80, 1 << 26),    # SARADC clock
    (CRU + 0xA4, 1 << 19),    # SARADC clock gate
    (CRU + 0x80, 1 << 23),    # USB PHY clock
    (CRU + 0x94, 0x00280000),  # USB 24 MHz and GRF clocks
    (CRU + 0x98, 1 << 26),    # USB HCLK
    (CRU + 0xC0, 0x00070000),  # USB reset fields
}
SKIPPED = 0xFFFFFFFF
HIGH = 0x01000000
CAL_STACK = HIGH + 0x800
STATE = range(0x03007000, 0x03007200)
PROBE_STACK = range(0x03008000, 0x0300A000)
MARKER = 0x03007FE0
GUARDS = (CAL_STACK - 4, CAL_STACK, MARKER + 28)
DMAC2 = 0x01070000
GATE, RESET = CAL_GATES[0], CAL_RESETS[2]
CALB = b"CALB"

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts"))
from cal_probe import capture, decode
from phase5_verify import Live as HostLive



class SnapshotBoard(Board):
    def __init__(self, image, oled_healthy, guard, cal_override, presence):
        super().__init__(image, oled_healthy)
        self.registers = {
            address: 0x41234567 ^ (index * 0x01010101)
            for index, address in enumerate((*CRU_REGS, *NVIC0, ICSR, *I2S_REGS,
                                             *DMA_REGS, *NVIC1))
        }
        self.legacy_registers = set(self.registers)
        self.registers.update(zip(CAL_CLOCKS, (0x4020, 0x9501, 1, 1, 0x0330)))
        self.registers.update(dict.fromkeys((*CAL_GATES, *CAL_RESETS, *CAL_POWER, *CAL_CORE), 0))
        self.registers[CAL_GATES[0]] = self.registers[CAL_RESETS[2]] = 4
        self.registers.update(cal_override)
        for address, mask in (DMA_GUARDS | I2S_GUARDS).items():
            self.registers[address] &= ~mask
            if address == guard:
                self.registers[address] |= mask
        self.expected_reads = self.legacy_registers.copy()
        if guard in DMA_GUARDS:
            self.expected_reads.difference_update(DMA_REGS)
        if guard in I2S_GUARDS:
            self.expected_reads.difference_update(I2S_REGS)
        self.reads = set()
        self.cal_reads = set()
        self.cal_required = set((*CAL_CLOCKS, *CAL_GATES, *CAL_RESETS))
        self.cal_expected = self.cal_required.copy()
        if presence & 1:
            self.cal_expected.update(CAL_POWER)
        if presence & 2:
            self.cal_expected.update(CAL_CORE)
        self.menu_started = False
        self.high_calls = 0
        self.cpu.mem_map(TOP, RAM, UC_PROT_READ | UC_PROT_WRITE)
        self.cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, self.scratch_access,
                          begin=TOP, end=TOP + RAM - 1)
        self.cpu.mem_map(DMAC1, PAGE)
        self.cpu.mem_map(I2S1, PAGE)
        self.cpu.hook_add(UC_HOOK_CODE, self.high_entry, begin=ENTRY, end=ENTRY)
        for address, value in self.registers.items():
            self.cpu.mem_write(address, struct.pack("<I", value))

    def wait(self, condition, description, *, steps=2000, instructions=None):
        if instructions is None:
            # Unicorn 2.1.4 can report an invalid Thumb branch when sliced
            # near the memcpy IT block. Use larger slices with the same
            # instruction budget and let genuine emulator faults propagate.
            return super().wait(condition, description, steps=steps // 2,
                                instructions=2048)
        return super().wait(condition, description, steps=steps,
                            instructions=instructions)

    def scratch_access(self, cpu, kind, address, size, value, user):
        if address in STATE and address + size <= STATE.stop:
            return
        raise ValueError(f"firmware accessed scratch RAM at {address:#010x}")

    def verify_capture(self):
        check(self.reads == self.expected_reads,
              "snapshot missing reads at " +
              ", ".join(f"{address:#010x}" for address in sorted(self.expected_reads - self.reads)))
        check(self.cal_reads == self.cal_expected,
              "missing CAL reads at " +
              ", ".join(f"{address:#010x}" for address in sorted(self.cal_expected - self.cal_reads)))

    def high_entry(self, cpu, address, size, user):
        self.verify_capture()
        self.high_calls += 1

    def access(self, cpu, kind, address, size, value, user):
        read = kind == UC_MEM_READ
        if not self.menu_started and read and address in self.registers:
            check(self.values.get(VTOR) == IMAGE and size == 4
                  and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1,
                  f"snapshot read outside masked VTOR takeover at {address:#010x}")
            if self.cal_reads or address in self.cal_required - self.legacy_registers:
                check(self.reads == self.expected_reads, "CAL capture preceded DMA capture")
                check(address in self.cal_expected and address not in self.cal_reads,
                      f"unexpected or duplicate CAL read {address:#010x}")
                if address in (*CAL_POWER, *CAL_CORE):
                    check(set((*CAL_GATES, *CAL_RESETS)) <= self.cal_reads,
                          "PMU/GRF read before CAL guards")
                self.cal_reads.add(address)
                return
            check(address in self.expected_reads,
                  f"snapshot read guarded register {address:#010x}")
            check(address not in self.reads, f"duplicate snapshot read at {address:#010x}")
            if address in DMA_REGS:
                check(DMA_GUARDS.keys() <= self.reads, "DMAC1 read before its guards")
            if address in I2S_REGS:
                check(I2S_GUARDS.keys() <= self.reads, "I2S1 read before its guards")
            self.reads.add(address)
            return

        if address == VTOR and not read and value == IMAGE:
            super().access(cpu, kind, address, size, value, user)
            return

        check(not (DMAC1 <= address < DMAC1 + PAGE or I2S1 <= address < I2S1 + PAGE),
              f"unexpected DMAC1 or I2S1 access at {address:#010x}")
        menu_access = (read and address == GPIO2 or
                       not read and (address, value) in MENU_WRITES)
        check(menu_access or (address not in AUDIO_MMIO and address not in self.registers),
              f"unexpected audio or snapshot access at {address:#010x}")
        if not self.menu_started:
            self.verify_capture()
            self.menu_started = True
            # Change the live registers after capture, including all four guard bits.
            for register, initial in self.registers.items():
                cpu.mem_write(register, struct.pack("<I", initial ^ SKIPPED))
        super().access(cpu, kind, address, size, value, user)

    def snapshot_pages(self):
        for page, registers in enumerate(((*CRU_REGS, *NVIC0, ICSR, *I2S_REGS),
                                          DMA_REGS, NVIC1)):
            words = [self.registers[address] if address in self.expected_reads else SKIPPED
                     for address in registers]
            words.extend([0] * (13 - len(words)))
            yield struct.pack("<4s14I", b"DMA1", page, *words)

    def cal_pages(self, presence, result):
        clock = [self.registers[address] for address in (*CAL_CLOCKS, *CAL_GATES)]
        state = [self.registers[address] for address in CAL_RESETS] + [presence, result]
        for bit, registers in enumerate((CAL_POWER, CAL_CORE)):
            state.extend(self.registers[address] if presence & (1 << bit) else 0
                         for address in registers)
        return (struct.pack("<4s14I", b"CAL1", 0, *clock),
                struct.pack("<4s14I", b"CAL1", 1, *state, 0, 0, 0, 0))


class ProbeBoard(SnapshotBoard):
    """Run the linked Core B trampoline on a second emulated Cortex-M3."""

    def __init__(self, image, scenario):
        super().__init__(image, False, None, {}, 3)
        self.image = image[0]
        self.scenario = scenario
        self.command = False
        self.cru_writes = []
        self.ram_writes = []
        self.release_count = 0
        self.polls = 0
        self.live_regs = {addr: self.registers[addr] for addr in self.cal_expected}
        self.dma_regs = dict.fromkeys((DMAC1 + 0x398, DMAC1 + 0x3a0,
                                     DMAC2 + 0x398, DMAC2 + 0x3a0), 0)
        if scenario == "active DMA":
            self.dma_regs[DMAC2 + 0x3a0] = 1
        if scenario == "live clock changed":
            self.live_regs[CAL_CLOCKS[4]] = 0x8330
        if scenario == "gate already open":
            self.live_regs[GATE] = 0
        self.cpu.mem_map(HIGH, PAGE)
        self.cpu.mem_map(DMAC2, PAGE)
        self.cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, self.scratch_access,
                          begin=HIGH, end=HIGH + PAGE - 1)
        self.cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, self.access,
                          begin=DMAC2, end=DMAC2 + PAGE - 1)
        self.cpu.mem_write(TOP - PAGE, b"\xa5" * PAGE)
        self.cpu.mem_map(PROBE_STACK.start, len(PROBE_STACK), UC_PROT_READ | UC_PROT_WRITE)
        self.cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, self.scratch_access,
                          begin=PROBE_STACK.start, end=PROBE_STACK.stop - 1)
        self.cpu.mem_write(PROBE_STACK.start, b"\xa5" * len(PROBE_STACK))
        self.guard_words = [0xa5a50101, 0xb5b50202, 0xc5c50303]
        for addr, word in zip(GUARDS, self.guard_words):
            self.cpu.mem_write(addr, struct.pack("<I", word))
        # Every launch must clear an inherited success marker before release.
        self.cpu.mem_write(MARKER, CALB)

    def scratch_access(self, cpu, kind, addr, size, value, user):
        if addr in STATE and addr + size <= STATE.stop:
            check(not self.command or cpu.reg_read(UC_ARM_REG_SP) not in PROBE_STACK,
                  "CAL command stack escaped into reserved state")
            return
        if self.command and addr in PROBE_STACK and addr + size <= PROBE_STACK.stop:
            check(cpu.reg_read(UC_ARM_REG_SP) >= PROBE_STACK.start or
                  addr in (PROBE_STACK.start, PROBE_STACK.stop - 4),
                  "CAL command stack outside reserved bounds")
            return
        check(self.command and size == 4 and
              (addr in (*GUARDS, MARKER) or HIGH <= addr < HIGH + 1032),
              f"unreserved or unsolicited CAL SRAM access at {addr:#010x}")
        if kind != UC_MEM_READ:
            check(self.live_regs[RESET] & 4, "Core A wrote CAL RAM with CAL running")
            self.ram_writes.append((addr, value))
        if (kind == UC_MEM_READ and self.scenario == "image readback"
                and addr == HIGH + 4):
            cpu.mem_write(addr, struct.pack("<I", 0))

    def run_cal(self):
        check(self.cpu.mem_read(MARKER, 4) == bytes(4), "stale marker at CAL release")
        image = bytes(self.cpu.mem_read(HIGH, PAGE))
        sp, pc = struct.unpack_from("<II", image)
        fault, = struct.unpack_from("<I", image, 8)
        entry, marker = struct.unpack_from("<II", image, 1024)
        check(sp == HIGH + PAGE and marker == MARKER, "invalid linked CAL context")
        check(all(addr & 1 and IMAGE + 1024 <= addr < IMAGE + 0xf000
                  for addr in (pc, fault, entry)), "CAL entry outside resident RX")
        expected = list(range(HIGH, HIGH + 1032, 4))
        check([addr for addr, _ in self.ram_writes if addr in expected] == expected,
              "CAL released before the complete reset image was written")
        if self.scenario in ("timeout", "timer stalled", "fault"):
            return

        core = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
        core.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
        for base, size in ((0, PAGE), (HIGH, PAGE), (IMAGE, len(self.image)),
                           (MARKER & -PAGE, PAGE), (CAL_CORE[0] & -PAGE, PAGE)):
            core.mem_map(base, size)
        core.mem_write(0, image)
        core.mem_write(HIGH, image)
        core.mem_write(IMAGE, self.image)
        core.mem_write(CAL_CORE[0], struct.pack("<I", int(self.scenario != "wrong CAL ID")))
        core.reg_write(UC_ARM_REG_SP, sp)
        published = []

        def store(cpu, kind, addr, size, value, user):
            if CAL_STACK + 4 <= addr < HIGH + PAGE and addr + size <= HIGH + PAGE:
                return
            check((addr, size, value) == (MARKER, 4, int.from_bytes(CALB, "little"))
                  and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1,
                  f"unexpected Core B write at {addr:#010x}")
            published.append(value)

        def park(cpu, addr, size, user):
            check(IMAGE + 1024 <= addr < IMAGE + 0xf000,
                  f"Core B executed outside resident code at {addr:#010x}")
            if cpu.mem_read(addr, size) == b"\x30\xbf":
                cpu.emu_stop()

        core.hook_add(UC_HOOK_MEM_WRITE, store)
        core.hook_add(UC_HOOK_CODE, park)
        core.emu_start(pc, 0, count=1024)
        check(len(published) == int(self.scenario != "wrong CAL ID"), "wrong CAL store count")
        self.cpu.mem_write(MARKER, bytes(core.mem_read(MARKER, 4)))
        if self.scenario == "guard changed":
            self.cpu.mem_write(GUARDS[-1], bytes(4))

    def access(self, cpu, kind, addr, size, value, user):
        if self.command:
            read = kind == UC_MEM_READ
            if addr in self.live_regs or addr in self.dma_regs:
                check(size == 4 and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1,
                      f"unmasked or unaligned CAL access at {addr:#010x}")
                if read:
                    if addr == CAL_CORE[1] and self.release_count and not self.live_regs[RESET] & 4:
                        self.polls += 1
                        value = 4 if self.scenario == "fault" else 0
                    else:
                        value = (self.live_regs if addr in self.live_regs else self.dma_regs)[addr]
                    cpu.mem_write(addr, struct.pack("<I", value))
                else:
                    check(addr in (GATE, RESET) and value in (0x40000, 0x40004),
                          f"invalid CAL write {addr:#x}={value:#x}")
                    self.cru_writes.append((addr, value))
                    if self.scenario == "reset unconfirmed" and (addr, value) == (RESET, 0x40004):
                        return
                    self.live_regs[addr] = (self.live_regs[addr] & ~4) | (value & 4)
                    if (addr, value) == (RESET, 0x40000):
                        check(not self.live_regs[GATE] & 4, "release with CAL clock gated")
                        self.release_count += 1
                        self.run_cal()
                return
            if addr == CURRENT and read and self.scenario == "timer stalled":
                cpu.mem_write(addr, struct.pack("<I", (-19200 * self.ticks) & 0xffffff))
                return
        super().access(cpu, kind, addr, size, value, user)


class ProbeHid:
    """Bind the production capture/decoder to the Unicorn USB transport."""

    def __init__(self, board):
        self.board = board

    def set_report(self, report):
        self.board.command = report[:2] == b"\x01\x15"
        self.board.control(0x21, 9, 0x0300, length=64, payload=report)

    def get_report(self):
        reply = self.board.control(0xA1, 1, 0x0300, length=64)
        self.board.command = False
        return reply


def verify_probe(image, scenario, outcome, cleanup, releases, capture_path=None, *, trial):
    board = ProbeBoard(image, scenario)
    board.enumerate()
    live = Live(board)
    for bad in (b"", b"CALb", CALB + b"\x01", CALB + bytes(55) + b"\x01"):
        check(not any(live.exchange(0x15, 0xFF, bad)), "malformed CALB command accepted")
    check(not board.cru_writes and not board.ram_writes, "passive boot touched CAL resources")
    result = decode(capture(HostLive(ProbeHid(board))))
    check((result["outcome"], result["cleanup"], result["snapshots_match"])
          == (outcome, cleanup, True), f"unexpected CBP1 report {result}")
    check(result["passed"] == (outcome == "ready" and cleanup == "restored"),
          "host qualification verdict differs from fixture")
    check(board.release_count == releases, f"unexpected CAL release count {board.release_count}")
    if cleanup == "restored":
        check(((GATE, 0x40000) in board.cru_writes) == (scenario != "gate already open"),
              "incorrect inherited gate handling")
        check(board.cru_writes[-1] == ((RESET if scenario == "gate already open" else GATE), 0x40004),
              "wrong cleanup order")
        check([int.from_bytes(board.cpu.mem_read(addr, 4), "little") for addr in GUARDS]
              == board.guard_words, "original guard words not restored")
    if scenario == "timer stalled":
        check(board.polls == 4096, f"incorrect stalled timer cap {board.polls}")
    if scenario in ("timeout", "wrong CAL ID"):
        check(board.polls == 2, f"incorrect SysTick deadline {board.polls}")
    if outcome in ("dma_owner", "clock_profile"):
        check(not board.ram_writes and not board.cru_writes, "refusal made writes")
    writes = board.cru_writes.copy(), board.ram_writes.copy()
    duplicate = live.exchange(0x15, 0x95, CALB)
    check(duplicate == struct.pack("<4s14I", b"CBP1", 16, *([0] * 13))
          and writes == (board.cru_writes, board.ram_writes), "repeat launched CAL again")
    revision, _ = mirror(live, False)
    if trial and (outcome == "guard_or_restore_readback"
                  or cleanup in ("reset_unconfirmed", "gate_unconfirmed")):
        check(not any(live.exchange(5, 0xFF, b"EchoLab Loader")),
              "CAL quarantine returned a nonempty Loader refusal")
        deadline = board.ticks + 510
        board.wait(lambda: board.ticks >= deadline, "CAL quarantine past Loader deadline")
        check(board.reset_at is None and not board.reset_writes,
              "CAL quarantine allowed a Loader reset")
        live.diagnostics(False, revision, 0)
        print(f"CAL {scenario}: quarantine refused Loader and kept diagnostics readable", flush=True)
    else:
        verify_loader(live, revision, 0)
    stack = board.cpu.mem_read(TOP - PAGE, PAGE)
    first_written = next(index for index, byte in enumerate(stack) if byte != 0xa5)
    probe_stack = board.cpu.mem_read(PROBE_STACK.start, len(PROBE_STACK))
    first_probe = next((index for index, byte in enumerate(probe_stack) if byte != 0xa5), None)
    if first_probe is not None:
        path = f", command stack {PROBE_STACK.start + first_probe:#010x}"
    else:
        path = ""
    print(f"CAL {scenario}: {outcome}, {cleanup}, "
          f"Core A stack {TOP - PAGE + first_written:#010x}{path}", flush=True)
    if capture_path is not None:
        import json
        capture_path.write_text(json.dumps(result, indent=2) + "\n")


def verify_reservations(path):
    with path.open("rb") as stream:
        elf = ELFFile(stream)
        loads = [segment.header for segment in elf.iter_segments() if segment["p_type"] == "PT_LOAD"]
        check(len(loads) == 1, "expected one resident executable span")
        rx = loads[0]
        check((rx.p_vaddr, rx.p_paddr, rx.p_filesz, rx.p_memsz, rx.p_flags)
              == (IMAGE, IMAGE, 0x10000, 0x10000, 5), "unexpected monitor RX allocation")
        symbols = elf.get_section_by_name(".symtab")
        trial = bool(symbols.get_symbol_by_name("__txl2_start"))
        for name, expected in (("__scratch", TOP), ("__stack_floor", TOP - PAGE)):
            matches = symbols.get_symbol_by_name(name)
            check(matches and matches[0]["st_value"] == expected, f"unexpected {name} reservation")
        for section in elf.iter_sections():
            if section["sh_flags"] & 2:
                start, size = section["sh_addr"], section["sh_size"]
                check(not section["sh_flags"] & 1 and IMAGE <= start <= start + size <= IMAGE + 0x10000,
                      f"unexpected allocated section {section.name}")
    print("Reservations: RX [03050000,03060000), A stack [03003000,03004000), "
          "CAL page [01000000,01001000), marker [03007fe0,03008000), state [03007000,03007200), "
          "A command stack [03008000,0300a000)", flush=True)
    return trial


def verify_pages(live, expected, opcode=0x10):
    for page, payload in enumerate(expected):
        actual = live.exchange(opcode, opcode | 0x80, bytes((page,)))
        check(actual == payload,
              f"{payload[:4]} page {page}: got {actual.hex()}, expected {payload.hex()}")


def verify(image, home, next_frame, *, guard=None, oled_healthy=False, damaged=False,
           cal_override=(), presence=3, result=0):
    code, reset, fault = image
    if damaged:
        code = code[:-1] + bytes((code[-1] ^ 1,))
    board = SnapshotBoard((code, reset, fault), oled_healthy, guard, cal_override, presence)
    board.enumerate()
    board.wait(lambda: len(board.panel.packets) >= (43 if oled_healthy else 1),
               "OLED startup", steps=5000)
    check(board.high_calls == int(not damaged), f"unexpected high leaf calls: {board.high_calls}")

    live = Live(board)
    expected = tuple(board.snapshot_pages())
    cal = board.cal_pages(presence, result)
    verify_pages(live, expected)
    verify_pages(live, cal, 0x14)
    for bad in (b"\x03", b"\x00\x01", b"\x01" + bytes(58) + b"\x01"):
        check(not any(live.exchange(16, 0xFF, bad)), "malformed DMA request accepted")
    for bad in (b"\x02", b"\x00\x01", b"\x01" + bytes(58) + b"\x01"):
        check(not any(live.exchange(0x14, 0xFF, bad)), "malformed CAL request accepted")
    digest = checksum(code[-PAGE:])
    leaf = int.from_bytes(digest.to_bytes(4, "little"), "big") ^ ENTRY
    proof = struct.pack("<4sIII", b"RX64", digest, 0 if damaged else leaf, 0)
    check(live.exchange(12, 0x8C) == proof.ljust(60, b"\0"), "invalid RX64 proof")
    check(not any(live.exchange(12, 0xFF, b"\x01")), "malformed RX64 request accepted")

    revision, startup = mirror(live, oled_healthy)
    check(startup == home, "unexpected startup framebuffer")
    uptime = live.diagnostics(oled_healthy, revision, 0)
    live.input(struct.pack("<Bi", 1, 1))
    revision = live.frame(oled_healthy, next_frame, after=revision)
    check(live.diagnostics(oled_healthy, revision, 1) >= uptime, "diagnostic uptime went backwards")
    live.input(struct.pack("<Bi", 1, -1))
    revision = live.frame(oled_healthy, home, after=revision)
    board.wheel_right()
    revision = live.frame(oled_healthy, next_frame, after=revision)
    live.diagnostics(oled_healthy, revision, 2)
    verify_pages(live, expected)
    verify_pages(live, cal, 0x14)
    check(board.high_calls == int(not damaged), "high leaf ran again in the Live loop")

    if oled_healthy:
        board.wait(lambda: len(board.panel.packets) >= 43 + 3 * 16, "last OLED frame", steps=5000)
        pixels = b"".join(packet[2:] for packet in board.panel.packets
                          if packet.startswith(b"\x78\x40"))
        check(pixels[-512:] == next_frame[::-1].translate(REVERSE_BITS),
              "OLED differs from USB mirror")
    else:
        check(board.panel.packets == [b"\x78"] and board.panel.acks_read == 1
              and board.panel.bits is None, "OLED traffic continued after address NACK")
        verify_loader(live, revision, 2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="thumbv7m-none-eabi menu ELF")
    parser.add_argument("host_menu", type=Path, help="matching native menu renderer")
    parser.add_argument("--capture", type=Path, help="save the synthetic passing CBP1 capture")
    args = parser.parse_args()
    trial = verify_reservations(args.elf)
    image = load_image(args.elf, profile="menu64")
    check(len(image[0]) == 65536, "expected full 64 KiB RX span")
    home, next_frame = reference(args.host_menu), reference(args.host_menu, "right")
    check(home != next_frame, "wheel input must change the menu")
    scenarios = (
        ("OLED ACK, all readable", {"oled_healthy": True}),
        ("OLED NACK, all readable", {}),
        ("DMAC1 clock gated", {"guard": CRU + 0x9C}),
        ("DMAC1 held in reset", {"guard": CRU + 0xC4}),
        ("I2S1 clock gated", {"guard": CRU + 0xA0}),
        ("I2S1 held in reset", {"guard": CRU + 0xC0}),
        ("damaged high page", {"damaged": True}),
        ("PMU gated", {"cal_override": {CAL_GATES[3]: 1}, "presence": 2, "result": 1}),
        ("GRF gated", {"cal_override": {CAL_GATES[3]: 8}, "presence": 1, "result": 1}),
        ("PMU bridge gated", {"cal_override": {CAL_GATES[6]: 1}, "presence": 0, "result": 1}),
        ("wrong CPU", {"cal_override": {CAL_CORE[0]: 1}, "result": 2}),
        ("CAL already released", {"cal_override": {CAL_RESETS[2]: 0}, "result": 3}),
        ("high domain off", {"cal_override": {CAL_POWER[1]: 2}, "result": 4}),
        ("memory fabric gated", {"cal_override": {CAL_GATES[1]: 1}, "result": 5}),
        ("clock profile differs", {"cal_override": {CAL_CLOCKS[4]: 0x8330}, "result": 6}),
    )
    for label, options in scenarios:
        try:
            verify(image, home, next_frame, **options)
        except ValueError as error:
            raise ValueError(f"{label}: {error}") from error
        print(f"{label}: verified DMA1 and CAL1 pages, RX64 proof and Live menu", flush=True)
    for scenario, outcome, cleanup, releases in (
        ("ack", "ready", "restored", 1),
        ("gate already open", "ready", "restored", 1),
        ("timeout", "timeout", "restored", 1),
        ("wrong CAL ID", "timeout", "restored", 1),
        ("timer stalled", "timeout", "restored", 1),
        ("fault", "core_fault", "restored", 1),
        ("image readback", "sram_readback", "restored", 0),
        ("guard changed", "guard_or_restore_readback", "restored", 1),
        ("reset unconfirmed", "ready", "reset_unconfirmed", 1),
        ("live clock changed", "clock_profile", "not_attempted", 0),
        ("active DMA", "dma_owner", "not_attempted", 0),
    ):
        verify_probe(image, scenario, outcome, cleanup, releases,
                     args.capture if scenario == "ack" else None, trial=trial)



if __name__ == "__main__":
    try:
        main()
    except (ELFError, OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"verification failed: {error}") from error
