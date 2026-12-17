"""Decode a quiescent recorder.S SRAM snapshot, or assemble and test the leaf.

Usage: recorder.py SNAPSHOT
       recorder.py --selftest [--clang CLANG]

SNAPSHOT starts at the buffer header and includes all allocated slots.
Tick units and event IDs are defined by the caller. Selftests require Clang,
pyelftools, and Unicorn; decoding requires only the Python standard library.
"""

import argparse
import json
from pathlib import Path
import struct
import subprocess
import tempfile


HEADER = struct.Struct("<III")
ENTRY = struct.Struct("<IIII")
MAX_WORD = (1 << 32) - 1


def decode(snapshot):
    """Return the header and committed events from a complete raw buffer."""
    if len(snapshot) < HEADER.size:
        raise ValueError("snapshot is shorter than the recorder header")
    capacity, count, dropped = HEADER.unpack_from(snapshot)
    if count > capacity:
        raise ValueError(f"count {count} exceeds capacity {capacity}")
    size = HEADER.size + ENTRY.size * capacity
    if len(snapshot) != size:
        raise ValueError(f"snapshot has {len(snapshot)} bytes, expected {size}")

    events = []
    for index in range(count):
        tick, event, arg0, arg1 = ENTRY.unpack_from(snapshot, HEADER.size + index * ENTRY.size)
        events.append({"tick": tick, "event": event, "arg0": arg0, "arg1": arg1})
    return {"capacity": capacity, "count": count, "dropped": dropped, "events": events}


def assemble(clang):
    from elftools.elf.elffile import ELFFile

    source = Path(__file__).resolve().with_suffix(".S")
    artifacts = source.parents[2] / "target"
    artifacts.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="recorder-", dir=artifacts) as work:
        obj = Path(work) / "recorder.o"
        subprocess.run([
            clang, "--target=arm-none-eabi", "-mcpu=cortex-m3", "-mthumb",
            "-c", source, "-o", obj,
        ], check=True)
        with obj.open("rb") as stream:
            elf = ELFFile(stream)
            assert not any(section["sh_type"] in ("SHT_REL", "SHT_RELA")
                           for section in elf.iter_sections()), "recorder has relocations"
            symbol, = elf.get_section_by_name(".symtab").get_symbol_by_name("recorder_append")
            assert symbol["st_value"] & 1, "recorder entry is not Thumb"
            start = symbol["st_value"] & ~1
            section = elf.get_section(symbol["st_shndx"])
            return section.data()[start:start + symbol["st_size"]]


def exercise(code, code_base, capacity, dropped, calls):
    from unicorn import (
        UC_ARCH_ARM, UC_HOOK_MEM_WRITE, UC_MODE_MCLASS, UC_MODE_THUMB,
        UC_PROT_EXEC, UC_PROT_READ, UC_PROT_WRITE, Uc,
    )
    from unicorn import arm_const as arm

    page = 4096
    data_base = 0x20000000
    stack_base = data_base + 2 * page
    sp = stack_base + page
    # Exercise word alignment with a trailing sentinel and an unmapped page.
    size = HEADER.size + ENTRY.size * capacity
    buffer = data_base + page - size - 8
    return_address = code_base + page - 2
    cpu = Uc(UC_ARCH_ARM, UC_MODE_MCLASS | UC_MODE_THUMB)
    cpu.ctl_set_cpu_model(arm.UC_CPU_ARM_CORTEX_M3)
    cpu.mem_map(code_base, page, UC_PROT_READ | UC_PROT_EXEC)
    cpu.mem_write(code_base, code)
    for base in (data_base, stack_base):
        cpu.mem_map(base, page, UC_PROT_READ | UC_PROT_WRITE)
    cpu.mem_write(buffer - 4, b"\xa5" * (size + 8))
    cpu.mem_write(buffer, HEADER.pack(capacity, 0, dropped))

    gprs = [getattr(arm, f"UC_ARM_REG_R{i}") for i in range(13)]
    regs = [*gprs, arm.UC_ARM_REG_SP, arm.UC_ARM_REG_LR, arm.UC_ARM_REG_XPSR]
    writes = []

    def watch_write(_cpu, _access, address, width, _value, _data):
        if stack_base <= address < sp:
            assert sp - 12 <= address and address + width <= sp, "stack scratch exceeded"
        else:
            writes.append((address, width))

    cpu.hook_add(UC_HOOK_MEM_WRITE, watch_write)
    records = []
    for index in range(calls):
        # Vary all five APSR bits and include unsigned payload extremes.
        entry = (MAX_WORD - index, index, 0x80000000 + index, MAX_WORD)
        register_values = [buffer, *entry, *range(0xdead0005, 0xdead000d),
                           sp, return_address | 1, (1 << 24) | ((index % 32) << 27)]
        for reg, value in zip(regs, register_values, strict=True):
            cpu.reg_write(reg, value)
        writes.clear()
        cpu.emu_start(code_base | 1, return_address, count=64)
        assert cpu.reg_read(arm.UC_ARM_REG_PC) == return_address, "leaf did not return"
        assert [cpu.reg_read(reg) for reg in regs] == register_values, "register or APSR clobber"

        if len(records) < capacity:
            address = buffer + HEADER.size + len(records) * ENTRY.size
            expected_writes = [(address + offset, 4) for offset in range(0, ENTRY.size, 4)]
            expected_writes.append((buffer + 4, 4))
            records.append(entry)
        elif dropped < MAX_WORD:
            expected_writes = [(buffer + 8, 4)]
            dropped += 1
        else:
            expected_writes = []
        assert writes == expected_writes, "unexpected write or commit order"

        used = b"".join(ENTRY.pack(*record) for record in records)
        expected = HEADER.pack(capacity, len(records), dropped) + used
        expected += b"\xa5" * (size - len(expected))
        assert cpu.mem_read(buffer - 4, size + 8) == b"\xa5" * 4 + expected + b"\xa5" * 4
        assert decode(cpu.mem_read(buffer, size)) == {
            "capacity": capacity, "count": len(records), "dropped": dropped,
            "events": [dict(zip(("tick", "event", "arg0", "arg1"), record)) for record in records],
        }


def selftest(clang):
    code = assemble(clang)
    exercise(code, 0x10000, capacity=32, dropped=0, calls=64)
    exercise(code, 0x33000, capacity=0, dropped=MAX_WORD - 1, calls=2)
    assert decode(HEADER.pack(0, 0, 0))["events"] == []
    for bad in (b"", HEADER.pack(0, 1, 0), HEADER.pack(1, 0, 0), HEADER.pack(0, 0, 0) + b"\0"):
        try:
            decode(bad)
        except ValueError:
            continue
        raise AssertionError("malformed snapshot was accepted")
    print(f"PASS: {len(code)}-byte Cortex-M3 leaf, 66 Unicorn calls, snapshot decoding")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("snapshot", type=Path, nargs="?")
    parser.add_argument("--selftest", action="store_true")
    parser.add_argument("--clang", default="clang", help="assembler driver for --selftest")
    args = parser.parse_args()
    if args.selftest == (args.snapshot is not None):
        parser.error("specify either a snapshot or --selftest")
    if args.selftest:
        selftest(args.clang)
    else:
        try:
            print(json.dumps(decode(args.snapshot.read_bytes()), indent=2))
        except (OSError, ValueError) as error:
            parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
