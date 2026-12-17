#!/usr/bin/env python3
"""Verify stock USB, overlay ownership and Loader anchors in a local 1.6.0 slot."""

import argparse
from itertools import combinations
from pathlib import Path

import capstone as cs

from board_map import file_offset, module, word
from trace_hooks import SLOT_DIGEST, Validator, read_slot


# Branch operands name the overlay selected by the surrounding code. Several
# overlays share a virtual address, so the address alone cannot name a callee.
PATHS = (
    ("USB B-valid and stock transition",
     ((0, 0x5592, "ldr r0, [r0]", "ubfx r0, r0, #1, #1"),
      (0, 0x199BA, "bl @0:5590"),
      (0, 0x19AE8, "strb.w r8, [r0]"),
      (0, 0x19AEE, "bl @0:9a50"),
      (33, 0x2F98, "it eq", "bleq @0:3e5e"),
      (33, 0x2FD4, "bl @0:8fc2"),
      (0, 0x19B0C, "bl @0:8fc2"),
      (0, 0x19B2A, "bl @0:8fc2"),
      (0, 0x19BA0, "movs r0, #0xb", "bl @0:1b34a"))),
    ("USB mode selection and overlay loading",
     ((9, 0x274, "movs r1, #7", "movs r0, #0xa", "bl @0:1b79c"),
      (10, 0x62, "ldrb.w r0, [r0, #0x247]"),
      (10, 0x68, "cbz r0, #0x307945a", "cmp r0, #1"),
      (10, 0x6C, "it eq", "moveq r5, #4"),
      (10, 0x72, "movs r5, #1"),
      (10, 0x94, "movs r0, #0xc", "bl @0:1b79c"),
      (10, 0xB8, "movs r0, #0xb", "bl @0:1b79c"),
      (10, 0xA4, "blx r0"),
      (10, 0xC0, "blx r0"),
      (0, 0x1B6E2, "tst.w r6, #1"),
      (0, 0x1B6F0, "bl @0:1b622"),
      (0, 0x1B6F4, "tst.w r6, #2"),
      (0, 0x1B708, "bl @0:1b622"),
      (0, 0x1B70C, "and r0, r6, #4"),
      (0, 0x1B720, "strb r1, [r4], #1"),
      (11, 0x3EA, "bl @10:978"),
      (12, 0xC8A, "bl @10:978"))),
    ("Stock USB controller and shared control endpoint",
     ((10, 0x904, "movs r0, #0x15", "bl @0:1a3cc"),
      (0, 0x1A416, "str.w r5, [r3, r4, lsl #2]"),
      (10, 0x1EE, "movs r0, #0x15", "bl @0:1a41c"),
      (10, 0x8FA, "str r1, [r0, #4]"),
      (10, 0xB74, "ldr r0, [r4, #0x14]"),
      (10, 0x8CC, "blx r2"),
      (10, 0x10BA, "ite eq", "ldreq r1, [r7, #0x10]", "ldrne r1, [r7, #0x14]"),
      (10, 0x10C4, "bl @0:7a36"))),
    ("USB audio and local playback share codec and I²S setup",
     ((11, 0x6EA, "bl @0:4162"),
      (11, 0x71E, "bl @0:9d3c"),
      (33, 0x23DC, "bl @0:4162"),
      (33, 0x23F2, "bl @0:9d3c"))),
    ("Stock Loader reset request",
     ((9, 0x4AC, "bl @0:50b6"),
      (9, 0x4B4, "str r0, [r1]"),
      (9, 0x4C4, "str r0, [r1, #0x4c]"),
      (9, 0x4CA, "str r0, [r1]"),
      (21, 0x2F8, "bl @0:50b6"),
      (21, 0x300, "str r0, [r1]"),
      (21, 0x310, "str r0, [r1, #0x4c]"),
      (21, 0x316, "str r0, [r1]"))),
)

LITERALS = (
    (0, 0x5590, 0x500100E8),
    (0, 0x19AE6, 0x0300D0CC),
    (10, 0x5C, 0x0300D164),
    (10, 0x5E, 0x0300E6D4),
    (10, 0x902, 0x03079F4B),
    (0, 0x1A3F2, 0xE000ED08),
    (10, 0x8F2, 0x60080800),
    (10, 0xB6C, 0x60080000),
    (11, 0x3E6, 0x0300EA3C),
    (11, 0x682, 0x0300D0CC),
    (33, 0x237E, 0x0300D0CC),
    (12, 0xC88, 0x03021354),
    (9, 0x4B0, 0xE000ED08),
    (9, 0x4C0, 0x50020000),
    (9, 0x4C2, 0xFFFF18AF),
    (9, 0x4C6, 0xE000ED0C),
    (9, 0x4C8, 0x05FA0007),
    (21, 0x2FC, 0xE000ED08),
    (21, 0x30C, 0x50020000),
    (21, 0x30E, 0xFFFF18AF),
    (21, 0x312, 0xE000ED0C),
    (21, 0x314, 0x05FA0007),
)


def data_at(slot, index, address, size):
    _, _, _, load, base, length, *_ = module(slot, index)
    offset = address - base
    start = file_offset(slot, load) + offset
    if not 0 <= offset <= length - size or not 0 <= start <= len(slot) - size:
        raise ValueError(f"M{index}: initialized data range outside slot at {address:#x}")
    return slot[start:start + size]


def descriptors(config):
    offset = 0
    while offset < len(config):
        length = config[offset]
        if not 2 <= length <= len(config) - offset:
            raise ValueError("invalid USB descriptor length")
        yield config[offset:offset + length]
        offset += length


def descriptor_summary(slot, index, record):
    fields = data_at(slot, index, record + 4, 20)
    dev_len, device_at, config_len, *configs = (
        word(fields, offset) for offset in range(0, 20, 4)
    )
    device = data_at(slot, index, device_at, dev_len)
    if len(device) != 18 or tuple(device[:2]) != (18, 1):
        raise ValueError("invalid USB device descriptor")
    vid = int.from_bytes(device[8:10], "little")
    pid = int.from_bytes(device[10:12], "little")
    print(f"M{index} descriptor record {record:#010x}: USB {vid:04x}:{pid:04x}")
    for address in dict.fromkeys(configs):
        config = data_at(slot, index, address, config_len)
        if len(config) < 9 or tuple(config[:2]) != (9, 2):
            raise ValueError("invalid USB configuration descriptor")
        if int.from_bytes(config[2:4], "little") != len(config):
            raise ValueError("USB configuration length mismatch")
        print(f"  Configuration at {address:#010x}: {config[4]} interfaces")
        interface_class = ()
        for item in descriptors(config):
            kind = item[1]
            if kind == 4 and len(item) == 9:
                interface_class = tuple(item[5:8])
                class_code = "/".join(f"{value:02x}" for value in interface_class)
                print(f"    interface {item[2]} alt {item[3]} class {class_code}")
            elif kind == 5 and len(item) in (7, 9):
                transfer = ("control", "isochronous", "bulk", "interrupt")[item[3] & 3]
                packet = int.from_bytes(item[4:6], "little") & 0x7FF
                print(f"      endpoint {item[2]:#04x} {transfer} max packet {packet}")
            elif (interface_class == (1, 2, 0) and kind == 0x24
                  and len(item) == 11 and tuple(item[2:4]) == (2, 1) and item[7] == 1):
                rate = int.from_bytes(item[8:11], "little")
                print(f"      Type I format: {item[4]} channels, {item[6]} bits, {rate} Hz")


def overlay_summary(slot):
    ranges = []
    for index in (1, 10, 11, 12, 21, 22, 33):
        _, code, code_len, _, data, data_len, bss, bss_len = module(slot, index)
        for kind, start, length in (("code", code, code_len), ("data", data, data_len),
                                    ("BSS", bss, bss_len)):
            if length:
                ranges.append((index, kind, start, start + length))
    print("Overlapping occupied ranges among selected overlays (exclusive end):")
    for (i, a, start, end), (j, b, other_start, other_end) in combinations(ranges, 2):
        lo, hi = max(start, other_start), min(end, other_end)
        if i != j and lo < hi and (i in (10, 11, 12) or j in (10, 11, 12)):
            print(f"  M{i} {a} / M{j} {b}: [{lo:#010x}, {hi:#010x})")


def verify(slot):
    validator = Validator(slot, cs)
    for index, offset, value in LITERALS:
        validator.check_literal(index, offset, value)
    print(f"Pinned Echo Nano 1.6.0 slot SHA-256 {SLOT_DIGEST}")
    for label, sites in PATHS:
        print(label)
        for index, offset, *expected in sites:
            decoded = validator.check(index, offset, *expected)
            _, base, _ = validator.region(index)
            for ins in decoded:
                print(f"  M{index}+{ins.address - base:x}: {ins.mnemonic} {ins.op_str}")
    for index, offset, value in LITERALS:
        print(f"  M{index}+{offset:x} PC literal: {value:#010x}")
    m33_exit = word(data_at(slot, 33, 0x0302316C, 4), 0)
    if m33_exit != ((module(slot, 33)[1] + 0x2F80) | 1):
        raise ValueError("invalid M33 teardown callback")
    print(f"M33 teardown record {0x0302316C:#010x} -> M33+2f80")
    for mask, index, entry in ((1, 12, 0x86), (4, 11, 0x3C8)):
        record = 0x0300E6D4 + (0 if mask == 1 else 16)
        fields = data_at(slot, 10, record, 16)
        fn = word(fields, 4)
        if word(fields, 0) != mask or fn != ((module(slot, index)[1] + entry) | 1):
            raise ValueError(f"unexpected M10 mode record at {record:#x}")
        print(f"M10 mode record {record:#010x}: mask {mask}, init M{index}+{entry:x}")
    descriptor_summary(slot, 12, 0x03021354)
    descriptor_summary(slot, 11, 0x0300EA3C)
    hid = data_at(slot, 11, 0x0300EA1A, 33)
    if tuple(hid[:6]) != (5, 0x0C, 9, 1, 0xA1, 1) or tuple(hid[-3:]) != (0x81, 0x42, 0xC0):
        raise ValueError("unexpected stock HID usage or report type")
    print("M11 HID report: Consumer Control usage page 0x0c, usage 0x01, Input item")
    overlay_summary(slot)
    print("Static slot evidence only. Enumeration, playback and recovery are untested here.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("slot", type=Path, help="local pinned slot-0.bin backup")
    args = parser.parse_args()
    try:
        verify(read_slot(args.slot))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
