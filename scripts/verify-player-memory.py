#!/usr/bin/env python3
"""Check the linked live-player ELF and its standalone RAM layout offline."""

import argparse
from dataclasses import dataclass
from hashlib import sha256
from io import BytesIO
from itertools import pairwise
from pathlib import Path
import struct
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "board" / "image"))

try:
    from elftools.common.exceptions import ELFError
    from elftools.elf.elffile import ELFFile
except ModuleNotFoundError as error:
    if error.name != "elftools":
        raise
    raise SystemExit("Player memory check requires pyelftools (use the board Python environment).")

from nano import BASE, PLAYER_PROFILE, SP, elf_rx, read, require

KIB = 1024
PAGE = 4 * KIB
# Keep the runtime-only sizes tied to hello.ld, menu/{media,pcm,mp3}.rs
# and menu/usb/modes.rs. The linker symbols have addresses but no object sizes.
SCRATCH_BYTES = 16 * KIB
WAV_RING_BYTES = 8 * KIB
SCRATCH_MIN_GAP = 32
FRAME_BYTES = 37 * KIB
COMPRESSED_RING_BYTES = 32 * KIB
FAT_BYTES = USB_BYTES = 2 * KIB
STOCK_M0_END = 0x030766E4  # hello.ld and docs/driver-layout.md
STOCK_M33_DATA = 0x03022FC8  # also the base of the documented M60 overlay
PROOF_HASH = 0x8DB6112E  # menu/size.rs

SYMBOLS = (
    "LIVE_PLAYER", "__stack_floor", "__scratch", "__pcm_blocks", "__pcm_end",
    "__flac_frame", "__flac_ring", "__flac_fat", "__flac_end", "__usb_work",
    "__vectors", "Reset", "high_probe",
)


@dataclass(frozen=True)
class Span:
    name: str
    start: int
    end: int

    def __post_init__(self):
        require(0 <= self.start < self.end <= 1 << 32, f"invalid {self.name} range")

    @property
    def size(self):
        return self.end - self.start

    def contains(self, other):
        return self.start <= other.start and other.end <= self.end

    def __str__(self):
        return f"{self.name}: [{self.start:#010x}, {self.end:#010x}) ({self.size:,} B)"


def disjoint(*spans):
    for left, right in pairwise(sorted(spans, key=lambda span: span.start)):
        require(left.end <= right.start, f"{left.name} overlaps {right.name}")


def runtime_layout(symbols, sp, rx, high):
    require(symbols["LIVE_PLAYER"] == 1, "missing live-player profile marker")
    stack = Span("Stack", symbols["__stack_floor"], sp)
    scratch = Span("Scratch", symbols["__scratch"], symbols["__scratch"] + SCRATCH_BYTES)
    arena = Span("Codec arena", symbols["__flac_frame"], symbols["__flac_end"])
    # Audit-only guards. The lower stack page stays unmapped in the offline
    # replay. The codec tail is page rounding in live_flac_verify.py.
    stack_guard = Span("Below-stack guard page", SP - 2 * PAGE, SP - PAGE)
    codec_guard = Span("Codec page tail", 0x03021C00, 0x03022000)
    disjoint(stack_guard, stack, scratch, arena, codec_guard, rx)
    require(stack.size == PAGE and scratch.start == sp == SP,
            "expected 4 KiB descending stack immediately below scratch")
    require(arena.start == 0x03010000 and arena.end == codec_guard.start,
            "codec arena moved outside the live-player layout")

    wav_ring = Span("WAV PCM ring", scratch.end - WAV_RING_BYTES, scratch.end)
    media_state = Span("Media and PCM state budget", scratch.start, wav_ring.start)
    dma = Span("Inactive diagnostic PCM pool", symbols["__pcm_blocks"], symbols["__pcm_end"])
    require(dma.start == scratch.start and dma.size == 2 * 128 * 8 and
            media_state.contains(dma), "diagnostic PCM pool moved outside scratch prefix")

    frame = Span("FLAC/MP3 workspace", arena.start, symbols["__flac_ring"])
    ring = Span("Compressed PCM ring", frame.end, symbols["__flac_fat"])
    fat = Span("FAT link cache", ring.end, arena.end)
    usb = Span("USB DAC/File workspace", symbols["__usb_work"], symbols["__usb_work"] + USB_BYTES)
    require((frame.size, ring.size, fat.size) == (FRAME_BYTES, COMPRESSED_RING_BYTES, FAT_BYTES),
            "unexpected codec workspace, ring or FAT partition")
    require(usb.start == frame.start and frame.contains(usb), "USB overlay outside codec workspace")
    for span in (scratch, dma, frame, ring, fat, usb, wav_ring):
        require(span.start % 32 == 0, f"{span.name} is not 32-byte aligned")
    require(rx.contains(high) and high.end == rx.end and high.size == PAGE,
            "high page must occupy the last RX page")
    require(rx.end <= STOCK_M0_END and codec_guard.end <= STOCK_M33_DATA,
            "player allocation crosses recorded stock boundary")

    return stack_guard, stack, scratch, media_state, wav_ring, dma, arena, frame, ring, fat, usb, codec_guard


def qualify(raw):
    # Reuse packaging checks for PT_LOAD, vectors, writable sections, high
    # page location, and Cortex-M3 ISA. No packaging or deployment is performed.
    rx_bytes = elf_rx(raw, PLAYER_PROFILE)
    elf = ELFFile(BytesIO(raw))
    symtab = elf.get_section_by_name(".symtab")
    require(symtab is not None and symtab["sh_type"] == "SHT_SYMTAB",
            "expected unstripped linker symbols")
    symbols = {}
    for name in SYMBOLS:
        matches = symtab.get_symbol_by_name(name) or []
        require(len(matches) == 1 and matches[0]["st_shndx"] != "SHN_UNDEF",
                f"expected one defined {name} symbol")
        symbols[name] = matches[0]["st_value"]

    rx = Span("RX image", BASE, BASE + len(rx_bytes))
    load, = elf.iter_segments(type="PT_LOAD")
    allocated = {}
    for section in elf.iter_sections():
        if section["sh_flags"] & 2 and section["sh_size"]:  # SHF_ALLOC
            start = section["sh_addr"]
            span = Span(section.name, start, start + section["sh_size"])
            require(rx.contains(span) and section["sh_offset"] - load["p_offset"] == start - BASE,
                    f"{section.name} file bytes disagree with its RX address")
            require(section.name not in allocated, f"duplicate allocated section {section.name}")
            allocated[section.name] = span
    disjoint(*allocated.values())
    vectors = allocated.get(".vectors")
    require(vectors is not None and vectors.start == symbols["__vectors"] == BASE and
            vectors.size == 1024, "unexpected linked vector table")
    sp, reset = struct.unpack_from("<II", rx_bytes)
    require(reset == symbols["Reset"], "Reset symbol disagrees with vector table")

    high = allocated[".high_page"]
    require(symbols["high_probe"] == ((high.end - 8) | 1), "unexpected Thumb high_probe entry")
    checksum = 0x811C9DC5
    for byte in rx_bytes[high.start - BASE:high.end - BASE]:
        checksum = ((checksum ^ byte) * 0x01000193) & 0xFFFFFFFF
    require(checksum == PROOF_HASH, "high-page bytes fail the firmware proof checksum")

    spans = runtime_layout(symbols, sp, rx, high)
    stack_guard, stack, scratch, media, wav, dma, arena, frame, ring, fat, usb, codec_guard = spans
    low_end = max(span.end for span in allocated.values() if span != high)
    return [
        f"ELF SHA-256 {sha256(raw).hexdigest()}",
        str(rx),
        str(high),
        f"Low RX ends at {low_end:#010x} with {high.start - low_end:,} B to the high page",
        f"RX window remaining 0 B, with {STOCK_M0_END - rx.end:,} B to the recorded stock M0 end",
        "No writable loaded or allocated sections",
        *(str(span) for span in spans),
        f"Scratch compile-time minimum gap {SCRATCH_MIN_GAP} B between Media and PCM state",
        f"Stack-to-scratch gap {scratch.start - stack.end:,} B. Stack use requires a workload.",
        f"Scratch-to-codec gap {arena.start - scratch.end:,} B",
        f"Codec partitions use the full arena. USB leaves {frame.end - usb.end:,} B of the frame workspace unused.",
        f"Codec end to recorded stock M33/M60 data base {STOCK_M33_DATA - arena.end:,} B"
        f" ({STOCK_M33_DATA - codec_guard.end:,} B after codec page tail)",
        "Boot proof uses all scratch before Media, PCM state and WAV ring take ownership.",
        "The diagnostic DMA pool is inactive in live-player and aliases the scratch prefix.",
        "FLAC and MP3 share frame, compressed ring and FAT reservations one track at a time.",
        "USB DAC and File share the frame prefix after local playback and SD close.",
        "Hardware pending: standalone loader/cold boot, exclusive SRAM ownership and physical "
        "aliasing, stack high-water under real playback and USB, and SD/USB/I²S deadline margins.",
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="unstripped thumbv7m-none-eabi live-player menu")
    args = parser.parse_args()
    try:
        report = qualify(read(args.elf, 32 * 1024 * 1024))
    except (ELFError, OSError, ValueError) as error:
        parser.exit(1, f"Memory qualification failed: {error}\n")
    print("\n".join([str(args.elf), *report, "PASS: offline player memory layout"]))


if __name__ == "__main__":
    main()
