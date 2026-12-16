"""Identify an extracted Echo Nano retail IMG on the host. Never writes it."""

import argparse
import hashlib
from pathlib import Path
import stat
import struct
import sys
from typing import NamedTuple

IMAGE_SIZE = 0xB00004
HEADER = 512
COUNT = 91
ENTRY = struct.Struct("<8I")


class Release(NamedTuple):
    version: str
    header_copy: int
    code_size: int
    reset_word: int


# SHA-256 of whole IMG members, measured from the archives in docs/recovery.md.
KNOWN = {
    "a2e008ef3a471f8cb168b6c9c00e60654aa42ee1865faa1c64997126b9c3c730":
        Release("1.6.0", 0xA58000, 157412, 0x030661A7),
    "5970e2653fc098c6e85601f1a5701140fe9c23c2e58a2d022af749c86e342780":
        Release("3.0.0", 0xA5C000, 162404, 0x0306795B),
}


def identify(image: bytes) -> tuple[Release, str]:
    if len(image) != IMAGE_SIZE:
        raise ValueError(f"expected {IMAGE_SIZE} IMG bytes, got {len(image)}")
    if image[16:24] != b"Rockchip" or image[504:512] != b"RKnanoFW":
        raise ValueError("unexpected header magic")
    end, = struct.unpack_from("<I", image, 500)
    table_end = HEADER + 8 + COUNT * ENTRY.size
    if not table_end <= end <= len(image) - 4 - HEADER:
        raise ValueError("header copy offset outside payload")
    if image[:HEADER] != image[end:end + HEADER]:
        raise ValueError("header copy mismatch")

    base, count = struct.unpack_from("<II", image, HEADER)
    if (base, count) != (0x03050000, COUNT):
        raise ValueError("unexpected module table")
    for i in range(count):
        code, address, size, data, _, length, _, _ = ENTRY.unpack_from(
            image, HEADER + 8 + i * ENTRY.size
        )
        for kind, load, n in (("code", code, size), ("data", data, length)):
            if n and not table_end <= HEADER + load - base <= end - n:
                raise ValueError(f"module {i} {kind} out of bounds")
        if i == 0:
            if address != base or size < 8:
                raise ValueError("unexpected module 0 address or size")
            sp, reset = struct.unpack_from("<II", image, HEADER + code - base)
            if sp != 0x03004000 or not reset & 1 or not address <= reset - 1 < address + size:
                raise ValueError("unexpected module 0 prefix")
            profile = (end, size, reset)

    digest = hashlib.sha256(image).hexdigest()
    release = KNOWN.get(digest)
    if release is None:
        raise ValueError(f"unrecognized IMG sha256={digest}")
    if profile != (release.header_copy, release.code_size, release.reset_word):
        raise ValueError("release metadata mismatch")
    return release, digest


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    path = parser.parse_args().image
    try:
        info = path.stat()
        if not stat.S_ISREG(info.st_mode):
            raise ValueError("expected a regular file")
        if info.st_size != IMAGE_SIZE:
            raise ValueError(f"expected {IMAGE_SIZE} IMG bytes, got {info.st_size}")
        with path.open("rb") as source:
            release, digest = identify(source.read(IMAGE_SIZE + 1))
    except (OSError, ValueError) as error:
        print(f"Rejected: {error}", file=sys.stderr)
        return 1
    print(f"Echo Nano retail IMG {release.version} sha256={digest}")
    print(f"module 0 code bytes={release.code_size} first words=0x03004000 "
          f"0x{release.reset_word:08x} header copy=0x{release.header_copy:x}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
