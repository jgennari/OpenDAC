"""Verify a 1.6.0 hybrid PCM sine replacement entirely offline in Unicorn."""

import argparse
import io
import math
from pathlib import Path
import struct
import subprocess
import sys

from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_MEM_WRITE, UC_MODE_MCLASS, UC_MODE_THUMB, Uc, UcError
from unicorn.arm_const import (
    UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2,
    UC_ARM_REG_R3, UC_ARM_REG_R4, UC_ARM_REG_R5, UC_ARM_REG_R6, UC_ARM_REG_R7,
    UC_ARM_REG_R8, UC_ARM_REG_R9, UC_ARM_REG_R10, UC_ARM_REG_R11, UC_ARM_REG_R12,
    UC_ARM_REG_SP, UC_CPU_ARM_CORTEX_M3,
)

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "image"))
import loader_check
import nano

BASE = nano.BASE
RX_OFFSET = 0xF8C
RESET = 0x03058941
PATCHES = (
    (0x194F2, 0x194F4), (0x194F6, 0x194F8), (0x19506, 0x19516),
    (0x19520, 0x19540), (0x198D4, 0x198D6), (0x198E2, 0x198FC),
)
PERIOD = 32
WIDTHS = (16, 24, 32)
LENGTHS = (0, 1, 31, 32, 33, 63, 64, 65, 480, 512, 1024, 2044, 4096)
BUFFER = 0x03010000
STACK = 0x03040000
RETURN = 0x0304F000
STATE = 0x0300D7E8
INLINE_COUNT = STATE + 0x1C
CONFIG_POINTER = 0x03005000
CONFIG = 0x03006000
PRESERVED = (
    UC_ARM_REG_R4, UC_ARM_REG_R5, UC_ARM_REG_R6, UC_ARM_REG_R7, UC_ARM_REG_R8,
    UC_ARM_REG_R9, UC_ARM_REG_R10, UC_ARM_REG_R11, UC_ARM_REG_R12,
    UC_ARM_REG_SP, UC_ARM_REG_LR,
)
GUARD = bytes(range(0x70, 0x80))

require = nano.require


def assemble():
    source = Path(__file__).resolve().with_suffix(".S")
    obj = subprocess.run(
        ["clang", "--target=arm-none-eabi", "-mcpu=cortex-m3", "-mthumb",
         "-c", source, "-o", "-"],
        check=True, stdout=subprocess.PIPE,
    )
    elf = ELFFile(io.BytesIO(obj.stdout))
    require(not any(s["sh_type"] in ("SHT_REL", "SHT_RELA") for s in elf.iter_sections()),
            "overlay has unresolved relocations")
    return elf.get_section_by_name(".text").data()


def overlay(slot):
    nano.reference(slot)
    code = assemble()
    require(len(code) == 0x19C08, "unexpected overlay layout")
    patched = bytearray(slot)
    for start, end in PATCHES:
        patched[RX_OFFSET + start:RX_OFFSET + end] = code[start:end]
    return bytes(patched)


def expected_pcm(frames):
    samples = (round(127 * math.sin(math.tau * (i % PERIOD) / PERIOD)) << 17
               for i in range(frames))
    return b"".join(struct.pack("<ii", sample, sample) for sample in samples)


def run_route(rx, route, frames, width, *, sine):
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
    cpu.mem_map(0x03000000, 0x90000)
    cpu.mem_write(BASE, rx)
    size = frames * 8
    original = b"\x18\xED\x65\xB2" * (2 * frames)
    cpu.mem_write(BUFFER - len(GUARD), GUARD + original + GUARD)
    registers = {reg: 0xA5500000 + i for i, reg in enumerate(PRESERVED)}
    registers.update({UC_ARM_REG_SP: STACK, UC_ARM_REG_LR: RETURN | 1})

    def word(address, value):
        cpu.mem_write(address, struct.pack("<I", value))

    if route == "direct":
        entry, stop = BASE + 0x194E8, RETURN
        count = BUFFER - 0x40
        registers.update({UC_ARM_REG_R0: BUFFER, UC_ARM_REG_R1: count, UC_ARM_REG_R2: width})
    else:
        entry, stop = BASE + 0x198BE, BASE + 0x19914
        count = INLINE_COUNT
        registers.update({UC_ARM_REG_R7: STATE, UC_ARM_REG_R8: CONFIG_POINTER})
        word(CONFIG_POINTER, CONFIG)
        word(CONFIG + 0x9C, width)
        word(STATE + 0xC, BUFFER)
    registers[UC_ARM_REG_R3] = 0xA5500040
    for reg, value in registers.items():
        cpu.reg_write(reg, value)
    cpu.mem_write(count - 4, b"head" + struct.pack("<I", frames) + b"tail")

    stores = []
    if sine:
        def write(uc, access, address, size, value, user_data):
            stores.append((address, size))

        cpu.hook_add(UC_HOOK_MEM_WRITE, write)

    cpu.emu_start(entry | 1, stop, count=24 * frames + 100)
    case = f"{route} {frames} frames width={width}"
    require(cpu.reg_read(UC_ARM_REG_PC) == stop, f"{case}: did not reach stock continuation")
    require(all(cpu.reg_read(reg) == registers[reg] for reg in PRESERVED
                if sine or route != "direct" or reg != UC_ARM_REG_R12),
            f"{case}: preserved registers changed")
    count_out = frames if route == "direct" and width not in WIDTHS else 2 * frames
    require(cpu.mem_read(count - 4, 12) == b"head" + struct.pack("<I", count_out) + b"tail",
            f"{case}: count or adjacent bytes differ")
    observed = bytes(cpu.mem_read(BUFFER - len(GUARD), size + 2 * len(GUARD)))
    require(observed[:len(GUARD)] == observed[-len(GUARD):] == GUARD,
            f"{case}: buffer guard changed")
    scratch = tuple(cpu.reg_read(reg) for reg in
                    (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3))
    if sine:
        supported = width in WIDTHS
        require(observed == GUARD + (expected_pcm(frames) if supported else original) + GUARD,
                f"{case}: PCM mismatch")
        expected_stores = [(STACK - 8, 4), (STACK - 4, 4)] if route == "direct" else []
        if supported:
            expected_stores.extend((addr, 4) for addr in range(BUFFER + size - 4, BUFFER - 1, -4))
        if supported or route == "inline":
            expected_stores.append((count, 4))
        require(stores == expected_stores, f"{case}: unexpected store address, order or width")
    return scratch


def check(slot):
    patched = overlay(slot)
    stock_rx, _ = nano.layout(slot, 91)
    rx, _ = nano.layout(patched, 91)
    cases = 0
    for route in ("direct", "inline"):
        for frames in LENGTHS:
            stock_regs = {
                width: run_route(stock_rx, route, frames, width, sine=False)
                for width in ((16, 8) if route == "direct" else (*WIDTHS, 8))
            }
            for width in (*WIDTHS, 8):
                regs = run_route(rx, route, frames, width, sine=True)
                baseline_width = 16 if route == "direct" and width in WIDTHS else width
                # The inline loop leaves its final sample in r3.
                compared = 3 if route == "inline" and frames and width in WIDTHS else 4
                require(regs[:compared] == stock_regs[baseline_width][:compared],
                        f"{route} {frames} frames width={width}: stock scratch state differs")
                cases += 1
    print(f"{cases} Unicorn route cases passed (both routes, 16/24/32 plus unsupported width 8)")
    loaders = sorted((nano.TARGET / "ref").glob("NANO_*.img.raw"))
    require(len(loaders) == 2, "expected both local factory NandBoot2 fixtures")
    for loader in loaders:
        print(f"Loader replay from {loader.name}", flush=True)
        require(loader_check.replay(nano.read(loader, 18432), patched, rx, RESET) == nano.SP,
                "unexpected loader VTOR")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("slot", type=Path, help="pinned local stock 1.6.0 slot")
    args = parser.parse_args()
    try:
        check(nano.read(args.slot, nano.SLOT))
    except (OSError, ValueError, UcError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Hybrid PCM check failed: {error}\n")


if __name__ == "__main__":
    main()
