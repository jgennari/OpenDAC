"""Model the board GPIO and OLED bus for offline player replays."""

import struct

from unicorn import UC_MEM_READ
from unicorn.arm_const import UC_ARM_REG_PRIMASK, UC_ARM_REG_SP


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
