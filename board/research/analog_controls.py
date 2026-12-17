"""Check selected Echo Nano 1.6.0 analog-control paths entirely offline."""

import argparse
from pathlib import Path
from struct import pack

import capstone as cs
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_MCLASS, UC_MODE_THUMB, Uc, UcError
from unicorn.arm_const import (
    UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1,
    UC_ARM_REG_R2, UC_ARM_REG_R6, UC_ARM_REG_SP,
)

from trace_exit import HEAD, INIT, M0, M33, RECORD, STACK, STREAM, STUBS
from trace_hooks import Validator, read_slot
from stock_rails import file_offset, module


START, END = 0x19E8E, 0x19EF2
RESIDENT_DROPS = (("gpio", 2, 7, 0), ("gpio", 2, 17, 0), ("gpio", 2, 16, 0))
POWER_REQUESTS = (
    ("write", 0x0F0010, 0), ("write", 0x020000, 0x10),
    ("write", 0x0F0000, 0xFF), ("write", 0x020000, 0x40),
)


def poweroff_walk(slot, registered, stream):
    """Execute the resident PowerOffDetec list walk and actual M33 callback."""
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    cpu.mem_map(0x03000000, 0x90000)
    cpu.mem_map(0, 4096)  # The list walker clears a backlink through its null successor.
    for index in (0, 33):
        load, base, size, data, ram, length, *_ = module(slot, index)
        for source, destination, count in ((load, base, size), (data, ram, length)):
            offset = file_offset(slot, source)
            cpu.mem_write(destination, slot[offset:offset + count])

    cpu.mem_write(HEAD, pack("<I", RECORD if registered else 0))
    cpu.mem_write(RECORD, bytes(8))  # Next and previous pointers of the sole record.
    cpu.mem_write(INIT, b"\x01")
    cpu.mem_write(STREAM, pack("<H", stream))
    cpu.reg_write(UC_ARM_REG_R6, 0)  # Set by M0+19e56 before the selected span.
    cpu.reg_write(UC_ARM_REG_SP, STACK)
    events = []

    def hook(uc, pc, _size, _data):
        if pc == M33 + 0x2F80:
            events.append(("callback", uc.mem_read(INIT, 1)[0]))
        name = "write" if pc == M0 + 0x15518 else STUBS.get(pc)
        if name is None:
            return
        a, b, c = (uc.reg_read(reg) for reg in (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2))
        if name in ("write", "dispatch"):
            events.append((name, a, b))
        elif name == "gpio":
            events.append((name, a, b, c))
        elif name not in ("mux", "direction", "cleanup"):
            raise ValueError(f"unexpected stub at {pc:#x}: {name}")
        uc.reg_write(UC_ARM_REG_R0, 0)
        uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    cpu.hook_add(UC_HOOK_CODE, hook)
    cpu.emu_start((M0 + START) | 1, M0 + END, count=2000)
    if (cpu.reg_read(UC_ARM_REG_PC) != M0 + END
            or cpu.reg_read(UC_ARM_REG_SP) != STACK
            or cpu.mem_read(INIT, 1) != b"\x00"):
        raise ValueError("power-off walk did not finish with the audio-init flag clear")
    return tuple(events)


def check(slot):
    evidence = Validator(slot, cs)
    # Verify how the isolated walk connects to the two powerdown caller paths.
    evidence.check(0, 0x19E56, "movs r6, #0")
    evidence.check_literal(0, START, INIT)
    evidence.check_literal(0, 0x19E92, HEAD)
    evidence.check(0, 0x19E90, "strb r6, [r0]", "ldr r0, [pc, #0x224]", "bl @0:9a50")
    evidence.check(0, 0x19EFC, "bne @0:19fa4")
    evidence.check(0, 0x19EFE, "bl @0:5590", "cmp r0, #0", "beq @0:19f90")
    evidence.check(0, 0x19FAA, "bl @0:140c0")
    evidence.check(0, 0x199FC, "bl @0:140c0")
    evidence.check(0, 0x14116, "movs r1, #2", "movs r2, #0", "mov r0, r1")
    evidence.check(0, 0x1411C, "bl @0:8fc2", "bl @0:1563c")
    evidence.check(0, 0x1563C, "bx lr")
    evidence.check(0, 0x1416A, "mov.w r0, #0x3e8", "bl @0:19238")
    evidence.check(0, 0x14172, "movs r0, #0", "bl @0:15aba")
    evidence.check(0, 0x8FEC, "ldr r1, [r2, #0x50]", "movs r2, #1")
    evidence.check(0, 0x5272, "bl @0:8f88")
    evidence.check(0, 0x529A, "bl @0:8f88")
    evidence.check(0, 0x15794, "push {r4, r5, r6, lr}")
    evidence.check_literal(0, 0x15796, 0x090001)
    evidence.check(0, 0x157A0, "movs r1, #0xd", "movs r0, #0", "bl @0:8fe2")
    evidence.check(0, 0x157A8, "movs r1, #8", "movs r0, #2", "bl @0:8fe2")
    evidence.check_literal(0, 0x157B0, 0x0300426C)
    evidence.check(0, 0x157B2, "movs r0, #0", "cmp r4, #1", "strb r0, [r1, #3]")
    evidence.check(0, 0x157FA, "movs r1, #0xff", "mov r0, r6", "bl @0:15518")
    evidence.check(0, 0x1C5AA, "movs r2, #2", "movs r1, #0x11", "mov r0, r2")
    evidence.check(0, 0x1C5B0, "bl @0:4df8")
    evidence.check(0, 0x1C5B4, "movs r2, #2", "movs r1, #0x10", "mov r0, r2")
    evidence.check(0, 0x1C5BA, "bl @0:4df8")
    evidence.check(4, 0x94, "bl @0:4df8", "movs r2, #1")
    evidence.check(4, 0xA2, "b.w @0:4df8")
    evidence.check_literal(0, 0x3FA0, 0x090003)
    evidence.check(0, 0x3F9E, "movs r1, #0xac", "ldr r0, [pc, #0x190]", "bl @0:15518")
    evidence.check(0, 0x408C, "bic r0, r0, #0x10")

    for name, registered, stream, callback_events in (
        ("active M33", True, True, (("callback", 0), *POWER_REQUESTS,
                                   ("dispatch", 0xF1, 1), ("gpio", 2, 2, 0))),
        ("idle M33", True, False, (("callback", 0),)),
        ("empty list", False, False, ()),
    ):
        events = poweroff_walk(slot, registered, stream)
        if events != callback_events + RESIDENT_DROPS:
            raise ValueError(f"{name}: unexpected power-off walk {events!r}")
        print(f"{name}: {events!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("slot", type=Path, help="verified local 1.6.0 slot-0.bin")
    args = parser.parse_args()
    try:
        check(read_slot(args.slot))
    except (OSError, ValueError, UcError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
