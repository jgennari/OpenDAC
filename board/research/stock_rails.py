"""Inspect rail-related callsites in a verified local Echo Nano 1.6.0 slot."""

import argparse
from hashlib import sha256
from pathlib import Path
import stat
from struct import iter_unpack

import capstone as cs

from board_map import disassemble, file_offset, module, stock, word

SLOT_DIGEST = "20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45"
CALL_TARGETS = {
    0x3E5E: "codec teardown",
    0x3E86: "main codec initialization",
    0x4162: "codec initialization wrapper",
    0x140C0: "system shutdown",
    0x1563C: "shutdown stub",
}
CALLBACK_RECORDS = ((14, 0x0300E714), (33, 0x0302315C), (60, 0x03029320))
PINS = {(1, 4), (2, 2)}


def read_slot(path):
    if not stat.S_ISREG(path.stat().st_mode):
        raise ValueError("expected a regular slot backup file")
    with path.open("rb") as source:
        slot = source.read(stock.IMAGE_SIZE)
    if sha256(slot).hexdigest() != SLOT_DIGEST:
        raise ValueError("expected the verified Echo Nano 1.6.0 slot backup")
    return slot


def report_callbacks(slot):
    for index, record in CALLBACK_RECORDS:
        _, base, size, data, ram, length, *_ = module(slot, index)
        if not ram <= record <= ram + length - 0x14:
            raise ValueError("callback record outside module data")
        source = file_offset(slot, data) + record - ram
        for field in (8, 0xC, 0x10):
            pointer = word(slot, source + field)
            offset = (pointer & ~1) - base
            if not pointer & 1 or not 0 <= offset < size:
                raise ValueError("callback outside module code")
            print(f"M{index} data {record:#010x}+{field:x} -> {pointer:#010x} -> M{index}+{offset:x}")


def gpio_arguments(decoder, code, offset, base, tail_call):
    """Resolve three local moves, optionally separated by a tail-call epilogue."""
    width = 10 if tail_call else 6
    if offset < width:
        return None
    values = {}
    consumed = 0
    for _, size, mnemonic, operands in decoder.disasm_lite(
        code[offset - width:offset], base + offset - width
    ):
        consumed += size
        if tail_call and mnemonic == "pop.w" and operands.endswith(", lr}"):
            continue
        if size != 2 or mnemonic not in ("mov", "movs"):
            return None
        register, source = operands.split(", ")
        values[register] = int(source[1:], 0) if source.startswith("#") else values.get(source)
    if consumed != width:
        return None
    return tuple(values.get(register) for register in ("r0", "r1", "r2"))


def report_calls(slot):
    _, resident, *_ = module(slot, 0)
    targets = {resident + offset: name for offset, name in CALL_TARGETS.items()}
    gpio = resident + 0x8FC2
    decoder = cs.Cs(cs.CS_ARCH_ARM, cs.CS_MODE_THUMB | cs.CS_MODE_MCLASS)
    unresolved = 0
    for index in range(stock.COUNT):
        load, base, size, *_ = module(slot, index)
        source = file_offset(slot, load)
        code = slot[source:source + size]
        for index_halfword, (halfword,) in enumerate(iter_unpack("<H", code[:size & ~1])):
            if halfword & 0xF800 not in (0xE000, 0xF000):
                continue
            offset = 2 * index_halfword
            instruction = next(decoder.disasm_lite(code[offset:offset + 4], base + offset, 1), None)
            if not instruction or instruction[2] not in ("bl", "b", "b.w"):
                continue
            target = int(instruction[3][1:], 0)
            site = f"M{index}+{offset:x}"
            if target in targets:
                print(f"{site} -> M0+{target - resident:x} ({targets[target]})")
            elif target == gpio:
                arguments = gpio_arguments(decoder, code, offset, base, False)
                if arguments is None and instruction[2] != "bl":
                    arguments = gpio_arguments(decoder, code, offset, base, True)
                if arguments is None or None in arguments:
                    unresolved += 1
                elif arguments[:2] in PINS:
                    bank, pin, level = arguments
                    print(f"{site} -> M0+8fc2 GPIO{bank}.{pin}={level}")
    print(f"GPIO latch candidates without resolved local arguments: {unresolved}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("slot", type=Path)
    parser.add_argument("ranges", nargs="*", metavar="MODULE:START:END",
                        help="decimal module and hex offsets with exclusive end")
    args = parser.parse_args()
    try:
        slot = read_slot(args.slot)
        print(f"1.6.0 slot sha256={SLOT_DIGEST}")
        report_callbacks(slot)
        report_calls(slot)
        for span in args.ranges:
            disassemble(slot, span)
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
