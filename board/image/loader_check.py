"""Replay the pinned NandBoot2 application load offline. Never execute the app."""

import argparse
from hashlib import sha256
from pathlib import Path
import struct

from elftools.common.exceptions import ELFError
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_MCLASS, UC_MODE_THUMB, Uc, UcError
from unicorn.arm_const import (
    UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1,
    UC_ARM_REG_R2, UC_ARM_REG_R3, UC_ARM_REG_SP, UC_CPU_ARM_CORTEX_M3,
)

import nano
from nano import require

RAW_HASH = "54ae844a83e21a02008d040801001f02177127efd8c2fc18b05b8ef5c6f76366"
SECTOR = 512
VTOR = 0xE000ED08
RETURN = 0x0304F000


def replay(raw, slot, rx, reset, *, rejected=False):
    require(sha256(raw).hexdigest() == RAW_HASH, "unknown NandBoot2 SHA-256")
    require(len(slot) == nano.SLOT, "wrong slot size")
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
    cpu.mem_map(0x03000000, 0x90000)
    cpu.mem_map(0xE000E000, 4096)
    cpu.mem_write(0x0304A000, raw[0x114:0x114 + 0x4494])
    cpu.reg_write(UC_ARM_REG_SP, 0x03090000)
    cpu.reg_write(UC_ARM_REG_LR, RETURN | 1)
    cpu.reg_write(UC_ARM_REG_R0, 0)
    sectors = []
    reads = []

    def hook(uc, address, size, user):
        if address == RETURN:
            uc.emu_stop()
            return
        if address == 0x0304D2C4:
            reads.append(tuple(uc.reg_read(r) for r in
                               (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2)))
            return  # Run the byte reader, including its partial-sector handling.
        if address == 0x0304CABC:
            sector = uc.reg_read(UC_ARM_REG_R1)
            require(uc.reg_read(UC_ARM_REG_R2) == 1 and sector < len(slot) // SECTOR,
                    "unexpected sector request")
            sectors.append(sector)
            uc.mem_write(uc.reg_read(UC_ARM_REG_R3), slot[sector * SECTOR:(sector + 1) * SECTOR])
        uc.reg_write(UC_ARM_REG_R0, 0)
        uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    for addr in (RETURN, 0x0304D2C4, 0x0304CABC, 0x0304CA3E, 0x0304DE80):
        cpu.hook_add(UC_HOOK_CODE, hook, begin=addr, end=addr)
    # Stop on the branch itself first so even an invalid target cannot run.
    cpu.emu_start(0x0304D34D, 0x0304AB80, count=500_000)
    pc = cpu.reg_read(UC_ARM_REG_PC)
    if rejected:
        require(pc == RETURN and cpu.reg_read(UC_ARM_REG_R0) == 0xFFFFFFFF,
                "expected loader rejection")
        return
    require(pc == 0x0304AB80, "did not reach handoff")
    sp = cpu.reg_read(UC_ARM_REG_SP)
    lr = cpu.reg_read(UC_ARM_REG_LR)
    vtor, = struct.unpack("<I", cpu.mem_read(VTOR, 4))
    require(cpu.mem_read(nano.BASE, len(rx)) == rx, "loaded RX mismatch")
    require((sp, lr) == (nano.SP, reset),
            f"wrong handoff VTOR={vtor:#010x} SP={sp:#010x} LR={lr:#010x}")
    cpu.emu_start(pc | 1, reset & ~1, count=1)
    pc = cpu.reg_read(UC_ARM_REG_PC)
    require(pc == reset - 1 and cpu.reg_read(UC_ARM_REG_SP) == nano.SP, "wrong PC or SP")
    require(len(reads) == 9, "unexpected descriptor loop")
    if vtor == nano.BASE:
        require(reads[3] == (nano.CODE, len(rx), nano.BASE)
                and all(size == 0 for _, size, _ in reads[4:]), "unexpected startup reads")
        require(len(sectors) == 3 + (len(rx) + SECTOR - 1) // SECTOR, "extra sector reads")
    print(f"PC={pc:#010x} SP={sp:#010x} VTOR={vtor:#010x} RX={len(rx)} "
          f"sectors={len(sectors)} lengths={[r[1] for r in reads]}")
    return vtor


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("raw", type=Path)
    parser.add_argument("elf", type=Path)
    parser.add_argument("--profile", choices=nano.PROFILES, default="hello")
    parser.add_argument("--reference", action="store_true", help="also replay pinned backup")
    args = parser.parse_args()
    raw = nano.read(args.raw, 18432)
    if args.reference:
        backup = Path(nano.read(nano.TARGET / "usb/backup-path", 4096).decode().strip())
        require(backup.is_absolute(), "expected absolute backup directory")
        slot = nano.read(backup / "slot-0.bin", nano.SLOT)
        print(nano.reference(slot))
        rx, _ = nano.layout(slot, 91)
        require(replay(raw, slot, rx, 0x03058941) == nano.SP, "wrong installed VTOR")
    elf = nano.read(args.elf, 32 << 20)
    slot = nano.pack(nano.elf_rx(elf, args.profile), args.profile)
    rx = nano.verify(slot, elf, args.profile)
    require(replay(raw, slot, rx, nano.vectors(rx, args.profile)) == nano.BASE,
            f"wrong {args.profile} VTOR")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, ELFError, struct.error, UcError) as error:
        raise SystemExit(f"Replay failed: {error}") from None
