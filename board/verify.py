# /// script
# requires-python = ">=3.11"
# dependencies = ["pyelftools==0.32", "unicorn==2.1.4"]
# ///
"""Check and execute the local EchoLab proof ELF in an isolated Cortex-M3 model."""

import argparse
from pathlib import Path
import struct

from elftools.elf.elffile import ELFFile
from unicorn import (
    UC_ARCH_ARM, UC_HOOK_MEM_WRITE, UC_MODE_MCLASS, UC_MODE_THUMB,
    UC_PROT_EXEC, UC_PROT_READ, UC_PROT_WRITE, Uc, UcError,
)
from unicorn.arm_const import UC_ARM_REG_PC, UC_ARM_REG_SP, UC_CPU_ARM_CORTEX_M3

IMAGE = 0x03050000
IMAGE_SIZE = 16384
MARKER = 0x03000000
STACK = 0x03003000
PAGE = 4096
TOP = STACK + PAGE


def check(condition, message):
    if not condition:
        raise SystemExit(f"verification failed: {message}")


def inspect(elf):
    check(elf.elfclass == 32 and elf.little_endian and elf["e_machine"] == "EM_ARM"
          and elf["e_type"] == "ET_EXEC", "expected little-endian ARM ELF32 executable")
    attributes = elf.get_section_by_name(".ARM.attributes")
    check(attributes is not None, "missing ARM build attributes")
    tags = {
        attr.tag: attr.value
        for vendor in attributes.iter_subsections()
        for group in vendor.iter_subsubsections()
        for attr in group.iter_attributes()
    }
    # Arm ABI addenda, "The target-related attributes". Tag_CPU_arch 10 denotes Arm v7.
    check(tags.get("TAG_CPU_ARCH") == 10 and tags.get("TAG_CPU_ARCH_PROFILE") == ord("M")
          and tags.get("TAG_THUMB_ISA_USE") == 2, "expected Armv7-M Thumb-2")
    loads = sorted(elf.iter_segments(type="PT_LOAD"), key=lambda s: s["p_vaddr"])
    check(len(loads) == 2, "expected exactly two load segments")
    result, image = loads
    check(result["p_vaddr"] == result["p_paddr"] == MARKER and result["p_flags"] == 6
          and result["p_memsz"] == 4 and result["p_filesz"] == 0, "result must be one RW NOBITS word")
    check(image["p_vaddr"] == image["p_paddr"] == IMAGE and image["p_flags"] == 5
          and 8 < image["p_memsz"] == image["p_filesz"] <= IMAGE_SIZE, "invalid RX image")
    code = image.data()
    check(len(code) == image["p_filesz"], "truncated image")
    sp, reset = struct.unpack_from("<II", code)
    check(sp == TOP and sp % 8 == 0, "unexpected initial stack pointer")
    symbols = elf.get_section_by_name(".symtab")
    text = elf.get_section_by_name(".text")
    check(symbols is not None and text is not None, "need unstripped .text and .symtab")
    start = text["sh_addr"]
    end = start + text["sh_size"]
    check(IMAGE + 8 <= start < end <= IMAGE + len(code), ".text outside image")

    def function(name):
        matches = symbols.get_symbol_by_name(name)
        check(matches and len(matches) == 1, f"need one {name} symbol")
        address = matches[0]["st_value"]
        check(address & 1 and start <= address - 1 < end, f"{name} must be Thumb code in .text")
        return address

    check(reset == elf["e_entry"] == function("Reset"), "reset vector and entry disagree")
    return code, sp, reset, function("idle") - 1


def emulate(code, sp, reset, idle, expected):
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
    cpu.mem_map(IMAGE, IMAGE_SIZE, UC_PROT_READ | UC_PROT_EXEC)
    cpu.mem_write(IMAGE, code)
    cpu.mem_map(STACK, PAGE, UC_PROT_READ | UC_PROT_WRITE)
    cpu.mem_map(MARKER, PAGE, UC_PROT_READ | UC_PROT_WRITE)
    cpu.mem_write(MARKER, b"\xa5" * 4)
    cpu.reg_write(UC_ARM_REG_SP, sp)
    writes = []

    def watch_write(uc, access, address, size, value, data):
        if STACK <= address and address + size <= TOP:
            return
        writes.append((address, size, value))
        if len(writes) > 1 or address != MARKER or size != 4:
            uc.emu_stop()

    cpu.hook_add(UC_HOOK_MEM_WRITE, watch_write)
    try:
        cpu.emu_start(reset, idle, count=500_000)
    except UcError as error:
        raise SystemExit(f"emulation failed at {cpu.reg_read(UC_ARM_REG_PC):#x}: {error}") from error
    check(writes == [(MARKER, 4, expected)], f"unexpected non-stack writes {writes}")
    check(cpu.reg_read(UC_ARM_REG_PC) == idle, "did not reach idle within instruction budget")
    check(cpu.mem_read(MARKER, 4) == struct.pack("<I", expected), "marker readback mismatch")
    print(f"Cortex-M3 OK: RX {len(code)} bytes, SP {sp:#010x}, Reset {reset:#010x}, "
          f"[{MARKER:#010x}] = {expected:#010x}, reached idle")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("expected", type=lambda value: int(value, 0), help="host marker")
    args = parser.parse_args()
    with args.elf.open("rb") as file:
        emulate(*inspect(ELFFile(file)), args.expected)
