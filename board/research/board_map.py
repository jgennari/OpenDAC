"""Inspect 1.6.0 display dispatch and key scheduling without running firmware."""

import argparse
from pathlib import Path
import struct
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "recovery"))
import stock


def word(image, offset):
    return struct.unpack_from("<I", image, offset)[0]


def module(image, index):
    return stock.ENTRY.unpack_from(image, word(image, 0x6C) + 8 + 32 * index)


def file_offset(image, load):
    table = word(image, 0x6C)
    return table + load - word(image, table)


def report(image):
    table = word(image, 0x6C)
    count = word(image, table + 4)
    display = table + 8 + count * 32 + 0x1A4
    selector = word(image, display)
    index = selector + 3
    record = display + 8 + selector * 60
    print(f"display header {display:#x}, selector {selector}, record {record:#x}")
    for i in (0, 1, index, 6, 9, 32):
        load, base, length, *_ = module(image, i)
        print(f"M{i} IMG {file_offset(image, load):#x} VA {base:#010x} size {length:#x}")
    _, base, length, *_ = module(image, index)
    for slot, name in ((4, "init"), (0x18, "standby"), (0x1C, "wake")):
        pointer = word(image, record + slot)
        offset = (pointer & ~1) - base
        if not pointer & 1 or not 0 <= offset < length:
            raise ValueError(f"invalid {name} callback")
        print(f"{name} IMG {record + slot:#x} -> {pointer:#010x} -> M{index}+{offset:x}")

    _, _, _, load, ram, *_ = module(image, 0)
    data = file_offset(image, load) - ram
    task = data + 0x03005A40
    channels = data + 0x03005A1E
    print(f"key task IMG {task:#x}, interval {word(image, task + 8)} ticks, "
          f"callback {word(image, task + 16):#010x}")
    print("ADC channel table", list(image[channels:channels + 4]))


def disassemble(image, span):
    import capstone as cs

    number, start, end = span.split(":")
    index = int(number)
    start, end = int(start, 16), int(end, 16)
    if not 0 <= index < stock.COUNT:
        raise ValueError("module out of range")
    load, base, length, *_ = module(image, index)
    if start % 2 or end % 2 or not 0 <= start < end <= length:
        raise ValueError("expected halfword-aligned range within module code")
    source = file_offset(image, load)
    decoder = cs.Cs(cs.CS_ARCH_ARM, cs.CS_MODE_THUMB | cs.CS_MODE_MCLASS)
    decoder.detail = True
    cursor = base + start
    for ins in decoder.disasm(image[source + start:source + end], cursor):
        note = ""
        if ins.mnemonic in ("ldr", "ldr.w") and len(ins.operands) == 2:
            op = ins.operands[1]
            if op.type == cs.arm.ARM_OP_MEM and op.mem.base == cs.arm.ARM_REG_PC:
                pos = ((ins.address + 4) & ~3) + op.mem.disp - base
                if 0 <= pos <= length - 4:
                    note = f"  = {word(image, source + pos):#010x}"
        print(f"M{index}+{ins.address - base:04x} {ins.mnemonic:8} {ins.op_str}{note}")
        cursor = ins.address + ins.size
    if cursor != base + end:
        raise ValueError(f"decode stopped at M{index}+{cursor - base:x}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("ranges", nargs="*", metavar="MODULE:START:END",
                        help="decimal module, hex offsets, exclusive end (requires Capstone)")
    args = parser.parse_args()
    try:
        with args.image.open("rb") as source:
            image = source.read(stock.IMAGE_SIZE + 1)
        release, digest = stock.identify(image)
        if release.version != "1.6.0":
            raise ValueError("requires the verified 1.6.0 IMG")
        print(f"{release.version} sha256={digest}")
        report(image)
        for span in args.ranges:
            disassemble(image, span)
    except (ImportError, OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
