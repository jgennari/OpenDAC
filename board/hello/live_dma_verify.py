"""Verify the 64 KiB Live DMA and CAL handoff snapshots offline in Unicorn."""

import argparse
from pathlib import Path
import struct
import subprocess

from elftools.common.exceptions import ELFError
from unicorn import (
    UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_MEM_READ,
    UC_PROT_READ, UC_PROT_WRITE,
)
from unicorn.arm_const import UC_ARM_REG_PRIMASK

from live_buffer_verify import mirror
from live_rx_verify import AUDIO_MMIO
from live_size_verify import ENTRY, RAM, checksum
from live_verify import (
    GPIO2, IMAGE, PAGE, REVERSE_BITS, TOP, VTOR,
    Board, Live, check, load_image, reference, verify_loader,
)

CRU = 0x40180000
I2S1 = 0x40030000
DMAC1 = 0x60000000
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

    @staticmethod
    def scratch_access(cpu, kind, address, size, value, user):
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
    args = parser.parse_args()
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


if __name__ == "__main__":
    try:
        main()
    except (ELFError, OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"verification failed: {error}") from error
