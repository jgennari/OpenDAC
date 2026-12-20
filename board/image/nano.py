# /// script
# requires-python = ">=3.11"
# dependencies = ["pyelftools==0.32"]
# ///
"""Offline Echo Nano diagnostic slot experiment. Only creates new target/*.candidate files."""

import argparse
from hashlib import sha256
from io import BytesIO
import os
from pathlib import Path
import stat
import struct
import sys

from elftools.common.exceptions import ELFError
from elftools.elf.elffile import ELFFile


TARGET = Path(__file__).resolve().parents[2] / "target"
SLOT = 0xB00000
FACTORY = "20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45"
BASE = 0x03050000
SP = 0x03004000
PLAYER_PROFILE = "menu152-player"
HARDWARE_PLAYER_PROFILE = "menu192-native"
NATIVE_RX_LIMITS = {
    "menu184-native": 184 * 1024,
    HARDWARE_PLAYER_PROFILE: 192 * 1024,
}
PLAYER_RX_LIMITS = {PLAYER_PROFILE: 152 * 1024, **NATIVE_RX_LIMITS}
PROFILES = (
    "hello", "menu", "menu64", "menu96-flac", *PLAYER_RX_LIMITS,
    "rocker", "probe", "pcm", "snapshot", "ack", "wake",
    "dacid", "dacstate", "dacmute", "loadtone", "txproof", "rxproof",
)
LIMIT = 0x4000
MENU_LIMIT = 0x8000
MENU64_LIMIT = 0x10000
MENU96_FLAC_LIMIT = 0x18000
MENU152_PLAYER_LIMIT = PLAYER_RX_LIMITS[PLAYER_PROFILE]
MENU_LIMITS = {
    "menu": MENU_LIMIT,
    "menu64": MENU64_LIMIT,
    "menu96-flac": MENU96_FLAC_LIMIT,
    **PLAYER_RX_LIMITS,
}
TABLE = 0x200
CODE = 0x400
PAIR = struct.Struct("<II")
MODULE = struct.Struct("<8I")
VECTORS = struct.Struct("<256I")


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def image_limit(profile):
    require(profile in PROFILES, "unknown profile")
    return MENU_LIMITS.get(profile, LIMIT)


def vectors(rx, profile="hello"):
    require(VECTORS.size + 2 <= len(rx) <= image_limit(profile) and len(rx) % 2 == 0,
            "invalid diagnostic size")
    sp, reset, *handlers = VECTORS.unpack_from(rx)
    require(sp == SP, "unexpected initial SP")
    for index, pointer in enumerate([reset, *handlers], 1):
        if index in (7, 8, 9, 10, 13):
            require(pointer == 0, f"nonzero reserved vector {index}")
        else:
            require(pointer & 1 and BASE + VECTORS.size <= pointer - 1 <= BASE + len(rx) - 2,
                    f"invalid Thumb vector {index}")
    return reset


def elf_rx(raw, profile="hello"):
    elf = ELFFile(BytesIO(raw))
    require(elf.elfclass == 32 and elf.little_endian and elf["e_machine"] == "EM_ARM"
            and elf["e_type"] == "ET_EXEC", "expected ARM ELF32 little-endian executable")
    loads = list(elf.iter_segments(type="PT_LOAD"))
    require(len(loads) == 1, "expected one PT_LOAD")
    segment = loads[0]
    require(segment["p_flags"] == 5 and segment["p_paddr"] == segment["p_vaddr"] == BASE,
            "expected RX at 0x03050000")
    size = segment["p_filesz"]
    require(size == segment["p_memsz"] <= image_limit(profile), "unexpected RX size or BSS")
    rx = segment.data()
    require(len(rx) == size, "truncated RX")
    require(vectors(rx, profile) == elf["e_entry"], "ELF entry disagrees with reset")
    for section in elf.iter_sections():
        if section["sh_flags"] & 2 and section["sh_size"]:  # SHF_ALLOC
            require(not section["sh_flags"] & 1 and section["sh_type"] != "SHT_NOBITS"
                    and segment.section_in_segment(section), "unexpected allocated section")
    text = elf.get_section_by_name(".text")
    require(text is not None and text["sh_flags"] == 6 and segment.section_in_segment(text),
            "expected executable .text in RX")
    start = text["sh_addr"]
    require(start >= BASE + VECTORS.size and all(
        start <= pointer - 1 <= start + text["sh_size"] - 2
        for pointer in VECTORS.unpack_from(rx)[1:] if pointer
    ), "vector outside .text")
    if profile in PLAYER_RX_LIMITS:
        high = elf.get_section_by_name(".high_page")
        page = BASE + PLAYER_RX_LIMITS[profile] - 4096
        require(size == PLAYER_RX_LIMITS[profile] and high is not None
                and high["sh_addr"] == page and high["sh_size"] == 4096
                and high["sh_flags"] == 6 and segment.section_in_segment(high),
                f"expected player high page at {page:#010x}")
        if profile in NATIVE_RX_LIMITS:
            symtab = elf.get_section_by_name(".symtab")
            require(symtab is not None and symtab["sh_type"] == "SHT_SYMTAB",
                    "expected native RX linker symbols")
            for name, value in (("LIVE_NATIVE_RX_KIB", size // 1024),
                                ("LIVE_NATIVE_PROBE_PAGE", page)):
                matches = symtab.get_symbol_by_name(name) or []
                require(len(matches) == 1 and matches[0]["st_shndx"] == "SHN_ABS"
                        and matches[0]["st_value"] == value, f"expected matching {name}")

    attrs = elf.get_section_by_name(".ARM.attributes")
    require(attrs is not None, "missing ARM attributes")
    tags = {attr.tag: attr.value
            for vendor in attrs.iter_subsections()
            for group in vendor.iter_subsubsections()
            for attr in group.iter_attributes()}
    require(tags.get("TAG_CPU_ARCH") == 10 and tags.get("TAG_CPU_ARCH_PROFILE") == ord("M")
            and tags.get("TAG_THUMB_ISA_USE") == 2, "expected Armv7-M Thumb-2")
    return rx


def header(end, profile="hello"):
    require(profile in PROFILES, "unknown profile")
    h = bytearray(TABLE)
    # Fixed BCD 2000-01-01, independent of the build clock and any installed date.
    struct.pack_into("<HH", h, 0, 0x2000, 0x0101)
    struct.pack_into("<I8s", h, 0xC, 0x76543210, b"Rockchip")
    struct.pack_into("<32s", h, 0x30, b"EchoLab " + profile.encode("ascii"))
    struct.pack_into("<I", h, 0x50, 4)
    for offset in (0x54, 0x5C, 0x64):
        PAIR.pack_into(h, offset, TABLE, 0)
    PAIR.pack_into(h, 0x6C, TABLE, end - TABLE)
    struct.pack_into("<I", h, 0x19C, 1)
    mirror = (end + 0x3FFF) & ~0x3FFF
    struct.pack_into("<I8s", h, 0x1F4, mirror, b"RKnanoFW")
    return h, mirror


def pack(rx, profile="hello"):
    vectors(rx, profile)
    slot = bytearray(SLOT)
    end = (CODE + len(rx) + 3) & ~3
    h, mirror = header(end, profile)
    slot[:TABLE] = slot[mirror:mirror + TABLE] = h
    PAIR.pack_into(slot, TABLE, BASE, 1)
    # NandBoot2 takes VTOR from the data destination even when data length is zero.
    MODULE.pack_into(slot, TABLE + 8, BASE + CODE - TABLE, BASE, len(rx),
                     BASE + end - TABLE, BASE, 0, SP, 0)
    slot[CODE:CODE + len(rx)] = rx
    return bytes(slot)


def layout(slot, expected_count):
    """Validate the shared slot structure and translate module source addresses."""
    require(len(slot) == SLOT, "wrong slot size")
    require(slot[16:24] == b"Rockchip" and slot[504:512] == b"RKnanoFW", "bad magic")
    mirror, = struct.unpack_from("<I", slot, 500)
    start, length = PAIR.unpack_from(slot, 0x6C)
    end = start + length
    require(start == TABLE and end <= mirror <= SLOT - TABLE and mirror % TABLE == 0,
            "invalid section or mirror bounds")
    require(slot[:TABLE] == slot[mirror:mirror + TABLE], "mirror mismatch")
    base, count = PAIR.unpack_from(slot, start)
    require(base == BASE and count == expected_count and count > 0, "unexpected module table")
    table_end = start + 8 + MODULE.size * count
    require(table_end <= end, "short module table")
    for i in range(count):
        entry = MODULE.unpack_from(slot, start + 8 + MODULE.size * i)
        for source, _, size in (entry[:3], entry[3:6]):
            if size:
                require(table_end <= start + source - base <= end - size,
                        f"module {i} source outside section")
        if i == 0:
            source, address, size = entry[:3]
            require(address == BASE and size >= 10, "unexpected startup module")
            offset = start + source - base
            startup = slot[offset:offset + size]
    return startup, mirror


def unpack(slot, profile="hello"):
    rx, _ = layout(slot, 1)
    # Also reject alternate source pointers, hidden resources, padding and RAM writes.
    require(pack(rx, profile) == slot, f"noncanonical {profile} slot")
    return rx


def verify(slot, raw, profile="hello"):
    rx = unpack(slot, profile)
    require(rx == elf_rx(raw, profile), "RX differs from ELF")
    return rx


def reference(slot):
    require(sha256(slot).hexdigest() == FACTORY, "unknown slot SHA-256")
    rx, mirror = layout(slot, 91)
    require((len(rx), mirror, *PAIR.unpack_from(rx)) == (157412, 0xA58000, SP, 0x030661A7),
            "unexpected installed profile")
    return f"installed 1.6.0 sha256={FACTORY} modules=91 RX={len(rx)} mirror={mirror:#x}"


def read(path, limit):
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as stream:
        info = os.fstat(stream.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_size <= limit, "expected bounded regular file")
        data = stream.read(limit + 1)
        require(len(data) <= limit, "expected bounded regular file")
        return data


def emit(path, content):
    require(path.absolute().parent == TARGET and path.suffix == ".candidate",
            "output must be directly under target/ with suffix .candidate")
    directory = os.open(TARGET, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fd = os.open(path.name, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600, dir_fd=directory)
        with os.fdopen(fd, "wb") as stream:
            stream.write(content)
    finally:
        os.close(directory)
    print(f"{path} bytes={len(content)} sha256={sha256(content).hexdigest()}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    create = commands.add_parser("pack")
    create.add_argument("elf", type=Path)
    create.add_argument("-o", "--output", type=Path, default=TARGET / "hello.candidate")
    extract = commands.add_parser("unpack")
    extract.add_argument("slot", type=Path)
    extract.add_argument("-o", "--output", type=Path, default=TARGET / "hello.rx.candidate")
    check = commands.add_parser("verify")
    check.add_argument("slot", type=Path)
    check.add_argument("elf", type=Path)
    for cmd in (create, extract, check):
        cmd.add_argument("--profile", choices=PROFILES, default="hello")
    commands.add_parser("reference")
    args = parser.parse_args()
    try:
        if args.action == "reference":
            backup = read(TARGET / "usb/backup-path", 4096).decode().strip()
            require(Path(backup).is_absolute(), "expected absolute backup directory")
            print(reference(read(Path(backup) / "slot-0.bin", SLOT)))
            return 0
        if args.action == "pack":
            rx = elf_rx(read(args.elf, 32 << 20), args.profile)
            slot = pack(rx, args.profile)
            require(unpack(slot, args.profile) == rx, "round trip failed")
            emit(args.output, slot)
        else:
            slot = read(args.slot, SLOT)
            if args.action == "unpack":
                rx = unpack(slot, args.profile)
                emit(args.output, rx)
            else:
                rx = verify(slot, read(args.elf, 32 << 20), args.profile)
        print(f"{args.profile} RX={len(rx)} base={BASE:#010x} SP={SP:#010x} reset={vectors(rx, args.profile):#010x} "
              f"rx_sha256={sha256(rx).hexdigest()}")
    except (OSError, ValueError, ELFError, struct.error) as error:
        parser.exit(1, f"Rejected: {error}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
