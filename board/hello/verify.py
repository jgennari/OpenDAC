# /// script
# requires-python = ">=3.11"
# dependencies = ["pyelftools==0.32", "unicorn==2.1.4"]
# ///
"""Run the linked EchoLab hello ELF and decode its GPIO writes offline."""

import argparse
from pathlib import Path
import struct

from elftools.common.exceptions import ELFError
from elftools.elf.elffile import ELFFile
from unicorn import (
    UC_ARCH_ARM, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_MEM_READ,
    UC_MODE_MCLASS, UC_MODE_THUMB, UC_PROT_EXEC, UC_PROT_READ, UC_PROT_WRITE,
    Uc, UcError,
)
from unicorn.arm_const import (
    UC_ARM_REG_PC, UC_ARM_REG_PRIMASK, UC_ARM_REG_SP, UC_CPU_ARM_CORTEX_M3,
)

IMAGE = 0x03050000
TOP = 0x03004000
PAGE = 4096
VTOR = 0xE000ED08
MUX = 0x5001000C
DATA, DIR, INPUT = 0x40160000, 0x40160004, 0x40160050
SDA, SCL = 1 << 24, 1 << 25
LINES = SDA | SCL


def check(condition, message):
    if not condition:
        raise ValueError(message)


def inspect(elf):
    check(elf.elfclass == 32 and elf.little_endian and elf["e_machine"] == "EM_ARM"
          and elf["e_type"] == "ET_EXEC", "expected little-endian ARM ELF32 executable")
    attrs = elf.get_section_by_name(".ARM.attributes")
    check(attrs is not None, "missing ARM build attributes")
    tags = {attr.tag: attr.value
            for vendor in attrs.iter_subsections()
            for group in vendor.iter_subsubsections()
            for attr in group.iter_attributes()}
    check(tags.get("TAG_CPU_ARCH") == 10 and tags.get("TAG_CPU_ARCH_PROFILE") == ord("M")
          and tags.get("TAG_THUMB_ISA_USE") == 2, "expected Armv7-M Thumb-2")
    loads = list(elf.iter_segments(type="PT_LOAD"))
    check(len(loads) == 1, "expected one load segment")
    image = loads[0]
    code = image.data()
    check(image["p_vaddr"] == image["p_paddr"] == IMAGE and image["p_flags"] == 5
          and 1024 < len(code) == image["p_memsz"] == image["p_filesz"] <= 16384,
          "invalid RX image")
    for section in elf.iter_sections():
        if section["sh_flags"] & 2 and section["sh_size"]:  # SHF_ALLOC
            check(not section["sh_flags"] & 1 and section["sh_type"] != "SHT_NOBITS"
                  and image.section_in_segment(section), f"unexpected section {section.name}")

    symbols = elf.get_section_by_name(".symtab")
    text = elf.get_section_by_name(".text")
    check(symbols and text and text["sh_flags"] == 6, "need executable .text and .symtab")
    start = text["sh_addr"]
    end = start + text["sh_size"]
    check(IMAGE + 1024 <= start < end <= IMAGE + len(code), "invalid .text range")

    def function(name):
        matches = symbols.get_symbol_by_name(name)
        check(matches and len(matches) == 1, f"need one {name} symbol")
        address = matches[0]["st_value"]
        check(address & 1 and start <= address - 1 <= end - 2, f"invalid Thumb function {name}")
        return address

    reset, idle, fault = map(function, ("Reset", "idle", "fault"))
    check(len({reset, idle, fault}) == 3 and reset == elf["e_entry"], "bad entry points")
    vectors = struct.unpack_from("<256I", code)
    check(vectors[:2] == (TOP, reset), "incorrect initial SP or Reset")
    for index in range(2, 256):
        expected = 0 if index in (7, 8, 9, 10, 13) else fault
        check(vectors[index] == expected, f"incorrect vector {index}")
    return code, reset, idle, fault


class Panel:
    """Ideal pull-ups. The only slave action is pulling SDA low for ACK."""

    def __init__(self, ack):
        self.ack = ack
        self.bits = None
        self.packets = []
        self.acks_read = 0

    def edge(self, before, after):
        changed = before ^ after
        check(changed != LINES, "simultaneous SDA/SCL change")
        if changed == SDA and after & SCL:
            if not after & SDA:
                check(self.bits is None, "unexpected repeated START")
                self.bits = []
            else:
                # STOP raises SCL once more with SDA low before releasing SDA.
                check(self.bits and self.bits[-1] == 0 and len(self.bits) % 9 == 1,
                      "malformed STOP or incomplete byte")
                self.packets.append(bytes(
                    sum(bit << (7 - j) for j, bit in enumerate(self.bits[i:i + 8]))
                    for i in range(0, len(self.bits) - 1, 9)
                ))
                self.bits = None
        elif changed == SCL and after & SCL:
            check(self.bits is not None, "clock outside transaction")
            self.bits.append(int(bool(after & SDA)))
            if len(self.bits) % 9 == 0:
                check(after & SDA, "master did not release SDA for ACK")

    def sample(self, lines):
        if self.bits and len(self.bits) % 9 == 0 and lines & SCL:
            self.acks_read += 1
            if self.ack:
                return lines & ~SDA
        return lines


class Registers:
    def __init__(self, ack):
        self.panel = Panel(ack)
        self.values = {DATA: 0xA755AA55, DIR: 0x5BA55AA5, MUX: 0xA5A5}
        self.writes = []

    def access(self, cpu, kind, address, size, value, _):
        check(size == 4 and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1,
              f"expected masked interrupts and 32-bit MMIO at {address:#x}")
        regs = self.values
        if kind == UC_MEM_READ:
            check(address in (DATA, DIR, INPUT) and VTOR in regs, f"bad read {address:#x}")
            if address == INPUT:
                check(regs[MUX] & 15 == 0, "sample before mux selection")
                value = self.panel.sample(~regs[DIR] & LINES)
            else:
                value = regs[address]
            cpu.mem_write(address, struct.pack("<I", value))
            return

        self.writes.append((address, value))
        if address == VTOR:
            check(value == IMAGE and len(self.writes) == 1 and cpu.reg_read(UC_ARM_REG_SP) == TOP,
                  "invalid VTOR setup or initial stack")
        elif address == MUX:
            mask = value >> 16
            check(regs[MUX] & 15 and mask == 15 and value & mask == 0, "unexpected mux selection")
            check((regs[DATA] | regs[DIR]) & LINES == 0, "unsafe mux handoff")
            value = (regs[MUX] & ~mask) | (value & mask)
        else:
            check(address in (DATA, DIR) and VTOR in regs, f"bad write {address:#x}")
            check((regs[address] ^ value) & ~LINES == 0, "unrelated GPIO bit changed")
            if address == DATA:
                check((regs[DIR] | value) & LINES == 0, "expected low preload while released")
            elif regs[MUX] & 15 == 0:
                check(value & regs[DATA] & LINES == 0, "actively driven high")
                self.panel.edge(~regs[DIR] & LINES, ~value & LINES)
            else:
                check(value & LINES == 0, "expected both lines released before mux")
        regs[address] = value


def expected_packets(frame):
    # Pages0To3, brightness Level2. Independent framing of the host pixel bytes.
    config = bytes.fromhex(
        "ae 00 10 40 b0 81 25 a1 a6 23 07 a8 1f c8 d3 10 d5 80 d9 f1 da 02 db 30 8d 14 af"
    )
    packets = [bytes((0x78, 0, byte)) for byte in config]
    for page in range(4):
        packets.extend(bytes((0x78, 0, byte)) for byte in (0x10, 0, 0xB0 + page))
        packets.append(b"\x78\x40" + frame[128 * page:128 * (page + 1)])
    return packets


class PcmRegisters(Registers):
    """Synthetic cycle counts verify timing order and peak selection only."""

    def __init__(self, ack):
        super().__init__(ack)
        self.timer = []
        ctrl, load, val = 0xe000e010, 0xe000e014, 0xe000e018
        for ticks in (100000, 321000, 95000, 200000):
            self.timer.extend([(ctrl, 0), (load, 0xffffff), (val, 0), (ctrl, 5),
                               (ctrl, 0), (ctrl, None, 0), (val, None, 0x1000000 - ticks)])

    def access(self, cpu, kind, address, size, value, user):
        if self.timer and VTOR in self.values:
            item = self.timer.pop(0)
            check(size == 4 and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1 and
                  item[:2] == (address, None if kind == UC_MEM_READ else value),
                  f"bad timer access {address:#x}")
            if kind == UC_MEM_READ:
                cpu.mem_write(address, struct.pack("<I", item[2]))
            return
        super().access(cpu, kind, address, size, value, user)


class SnapshotRegisters(Registers):
    def __init__(self, ack):
        super().__init__(ack)
        self.reads = [
            (0x40180000, 0x4064), (0x40180004, 0x1442), (0x40180008, 0x01234567),
            (0x40180010, 0x11), (0x40180014, 0x331), (0x40180018, 0x100),
            (0x401800a0, 0x10), (0x50010020, 0xabc1), (0x50010040, 0xabc2),
            (0x50010044, 0xabc3), (0x500100bc, 0xabc4), (0x50030000, 0x40),
            (0x50030004, 0x60), (0x50030050, 0xff4b), (0x401800c4, 0x800),
        ]

    def access(self, cpu, kind, address, size, value, user):
        if self.reads and VTOR in self.values:
            expected, word = self.reads.pop(0)
            check(kind == UC_MEM_READ and size == 4 and address == expected
                  and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1,
                  f"unexpected snapshot access {address:#x}")
            cpu.mem_write(address, struct.pack("<I", word))
            return
        super().access(cpu, kind, address, size, value, user)


def emulate(code, reset, idle, fault, frame, ack, pcm=False, snapshot=False):
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
    cpu.mem_map(IMAGE, (len(code) + PAGE - 1) // PAGE * PAGE, UC_PROT_READ | UC_PROT_EXEC)
    cpu.mem_write(IMAGE, code)
    cpu.mem_map(TOP - PAGE, PAGE, UC_PROT_READ | UC_PROT_WRITE)
    for address in (DATA, MUX, VTOR):
        cpu.mem_map(address & -PAGE, PAGE, UC_PROT_READ | UC_PROT_WRITE)
    if snapshot:
        for base in (0x40180000, 0x50030000):
            cpu.mem_map(base, PAGE, UC_PROT_READ)
        io = SnapshotRegisters(ack)
    else:
        io = PcmRegisters(ack) if pcm else Registers(ack)
    cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, io.access,
                 begin=IMAGE + len(code), end=0xFFFFFFFF)
    cpu.reg_write(UC_ARM_REG_SP, TOP)
    terminal = idle if ack else fault
    try:
        cpu.emu_start(reset, terminal - 1, count=5_000_000)
        check(cpu.reg_read(UC_ARM_REG_PC) == terminal - 1, "terminal loop not reached")
        # fault starts with a 16-bit CPSID before the self-branch.
        cpu.emu_start(terminal, 0, count=4)
        check(cpu.reg_read(UC_ARM_REG_PC) == (idle - 1 if ack else fault + 1),
              "terminal loop did not hold")
    except (UcError, ValueError) as error:
        raise ValueError(f"PC {cpu.reg_read(UC_ARM_REG_PC):#x}: {error}") from error

    check(cpu.reg_read(UC_ARM_REG_SP) == TOP and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1,
          "unexpected final stack or interrupt mask")
    check(io.values[DIR] & LINES == 0 and io.panel.bits is None, "bus not released")
    packets = io.panel.packets
    expected = expected_packets(frame) if ack else [b"\x78"]
    check(len(packets) == len(expected), f"unexpected transaction count {len(packets)}")
    for index, (actual, wanted) in enumerate(zip(packets, expected)):
        check(actual == wanted, f"transaction {index} differs from host reference")
    check(io.panel.acks_read == sum(map(len, expected)), "incorrect ACK sample count")
    print(f"{'ACK' if ack else 'NACK'}: {len(io.writes)} MMIO writes, "
          f"{len(packets)} transactions, "
          f"{'512 frame bytes match host, idle' if ack else 'address only, fault'}")
    return io.writes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("expected", type=bytes.fromhex, help="host hello frame in hex")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--rxproof", type=Path, help="native ASP status renderer")
    mode.add_argument("--txproof", type=Path, help="native I2S TX renderer")
    mode.add_argument("--loadtone", type=Path, help="native load renderer")
    mode.add_argument("--dacmute", type=Path, help="native manual mute renderer")
    mode.add_argument("--dacstate", type=Path, help="native DAC state renderer")
    mode.add_argument("--dacid", type=Path, help="native ID renderer")
    mode.add_argument("--wake", type=Path, help="native pin test renderer")
    mode.add_argument("--ack", type=Path, help="native address probe renderer")
    mode.add_argument("--pcm", action="store_true")
    mode.add_argument("--snapshot", action="store_true")
    parser.add_argument("--trace", action="store_true", help="print each MMIO store in order")
    args = parser.parse_args()
    check(len(args.expected) == 512, "need a 512-byte host frame")
    with args.elf.open("rb") as file:
        image = inspect(ELFFile(file))
    print(f"Cortex-M3 RX {len(image[0])} bytes, SP {TOP:#010x}, Reset {image[1]:#010x}")
    if args.rxproof:
        from rx_verify import verify
        verify(image, args.rxproof)
        return
    if args.txproof:
        from tx_verify import verify
        verify(image, args.txproof)
        return
    if args.loadtone:
        from load_verify import verify
        verify(image, args.loadtone)
        return
    if args.dacmute:
        from id_verify import verify_mute
        verify_mute(image, args.dacmute)
        return
    if args.dacstate:
        from id_verify import verify
        verify(image, args.dacstate, state=True)
        return
    if args.dacid:
        from id_verify import verify
        verify(image, args.dacid)
        return
    if args.wake:
        from wake_verify import verify
        verify(image, args.wake)
        return
    if args.ack:
        from ack_verify import verify
        verify(image, args.ack)
        return
    for ack in (True, False):
        writes = emulate(*image, args.expected, ack, args.pcm, args.snapshot)
        if args.trace:
            for address, value in writes:
                print(f"{address:#010x} <- {value:#010x}")


if __name__ == "__main__":
    try:
        main()
    except (ELFError, OSError, ValueError) as error:
        raise SystemExit(f"verification failed: {error}") from error
