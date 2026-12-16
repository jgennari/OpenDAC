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
    UC_ARCH_ARM, UC_HOOK_BLOCK, UC_HOOK_MEM_WRITE, UC_MODE_MCLASS, UC_MODE_THUMB,
    UC_PROT_EXEC, UC_PROT_READ, UC_PROT_WRITE, Uc, UcError,
)
from unicorn.arm_const import UC_ARM_REG_PC, UC_ARM_REG_SP, UC_CPU_ARM_CORTEX_M3

IMAGE = 0x03050000
IMAGE_SIZE = 16384
MARKER = 0x03000000
STACK = 0x03003000
PAGE = 4096
WORKSPACE_BYTES = 11028
CARD_IMAGE_SIZE = 64 * 1024
MIN_HEADROOM = 512


def check(condition, message):
    if not condition:
        raise SystemExit(f"verification failed: {message}")


def inspect(elf, card=False):
    limit = CARD_IMAGE_SIZE if card else IMAGE_SIZE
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
          and result["p_memsz"] == (4 + WORKSPACE_BYTES if card else 4)
          and result["p_filesz"] == 0, "wrong RW NOBITS size")
    if card:
        scratch = elf.get_section_by_name(".scratch")
        check(scratch and scratch["sh_addr"] == MARKER + 4 and scratch["sh_size"] == WORKSPACE_BYTES
              and scratch["sh_type"] == "SHT_NOBITS", "wrong playback workspace")
    check(image["p_vaddr"] == image["p_paddr"] == IMAGE and image["p_flags"] == 5
          and 8 < image["p_memsz"] == image["p_filesz"] <= limit, "invalid RX image")
    code = image.data()
    check(len(code) == image["p_filesz"], "truncated image")
    sp, reset = struct.unpack_from("<II", code)
    check(sp == STACK + PAGE and sp % 8 == 0, "unexpected initial stack pointer")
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


def emulate(code, sp, reset, idle, expected, card=False):
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
    cpu.mem_map(IMAGE, CARD_IMAGE_SIZE if card else IMAGE_SIZE, UC_PROT_READ | UC_PROT_EXEC)
    cpu.mem_write(IMAGE, code)
    cpu.mem_map(STACK, sp - STACK, UC_PROT_READ | UC_PROT_WRITE)
    writable = PAGE * 3 if card else PAGE
    cpu.mem_map(MARKER, writable, UC_PROT_READ | UC_PROT_WRITE)
    cpu.mem_write(MARKER, b"\xa5" * writable)
    cpu.reg_write(UC_ARM_REG_SP, sp)
    writes = []
    cpu.mem_write(STACK, b"\xa5" * (sp - STACK))
    lowest = sp
    stack_floor = STACK + MIN_HEADROOM
    stack_violation = False

    def watch_stack(uc, address, size, data):
        nonlocal lowest
        current = uc.reg_read(UC_ARM_REG_SP)
        lowest = min(lowest, current)
        if current < stack_floor or current > sp:
            uc.emu_stop()

    cpu.hook_add(UC_HOOK_BLOCK, watch_stack)

    def watch_stack_write(uc, access, address, size, value, data):
        nonlocal stack_violation
        stack_violation = True
        uc.emu_stop()

    used = 4 + (WORKSPACE_BYTES if card else 0)

    def watch_write(uc, access, address, size, value, data):
        if MARKER + 4 <= address and address + size <= MARKER + used:
            return
        writes.append((address, size, value))
        if len(writes) > 1 or address != MARKER or size != 4:
            uc.emu_stop()

    cpu.hook_add(UC_HOOK_MEM_WRITE, watch_stack_write, begin=STACK, end=stack_floor - 1)
    cpu.hook_add(UC_HOOK_MEM_WRITE, watch_write, begin=MARKER, end=MARKER + writable - 1)
    try:
        cpu.emu_start(reset, idle, count=20_000_000 if card else 500_000)
    except UcError as error:
        raise SystemExit(f"emulation failed at {cpu.reg_read(UC_ARM_REG_PC):#x}: {error}") from error
    check(stack_floor <= cpu.reg_read(UC_ARM_REG_SP) <= sp,
          "SP outside stack budget at basic block entry")
    touched = len(cpu.mem_read(STACK, sp - STACK).lstrip(b"\xa5"))
    observed = max(touched, sp - lowest)
    check(not stack_violation and observed <= sp - stack_floor, "stack writes exceed budget")
    check(writes == [(MARKER, 4, expected)], f"unexpected non-stack writes {writes}")
    check(cpu.reg_read(UC_ARM_REG_PC) == idle, "did not reach idle within instruction budget")
    check(cpu.mem_read(MARKER, 4) == struct.pack("<I", expected), "marker readback mismatch")
    print(f"Cortex-M3 OK: RX {len(code)} bytes, SP {sp:#010x}, Reset {reset:#010x}, "
          f"[{MARKER:#010x}] = {expected:#010x}, observed stack use >= {observed} bytes, reached idle")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("expected", type=lambda value: int(value, 0), help="host marker")
    parser.add_argument("--card", action="store_true", help="use the larger simulated card memory map")
    args = parser.parse_args()
    with args.elf.open("rb") as file:
        image = inspect(ELFFile(file), args.card)
        if args.card:
            check(len(image[0]) <= 32 * 1024, "compact card RX exceeds 32 KiB (build via board/check.sh)")
        emulate(*image, args.expected, args.card)
