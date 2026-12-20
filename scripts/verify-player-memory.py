#!/usr/bin/env python3
"""Check the linked live-player ELF and its standalone RAM layout offline.

Native reports use the firmware layout with the PCM reserve.
"""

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

from nano import (BASE, HARDWARE_PLAYER_PROFILE, NATIVE_RX_LIMITS, PLAYER_PROFILE,
                  PLAYER_RX_LIMITS, SP, elf_rx, read, require)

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
NATIVE_DMA_BYTES = 11_532  # menu/native.rs requires this exact Scratch size.
NATIVE_INPUT_BYTES = 2 * KIB  # menu/native/source.rs
NATIVE_PCM_FRAME_BYTES = 8  # Two i32 samples.
STOCK_M0_END = 0x030766E4  # hello.ld and docs/driver-layout.md
STOCK_M33_DATA = 0x03022FC8  # also the base of the documented M60 overlay
SYSRAM1_END = 0x03090000  # RKNanoD TRM, table 12-1
HIGHRAM0_START = 0x01000000
HIGHRAM0_END = 0x01020000
CAL_RX_START = 0x01030000
HIGHRAM1_END = 0x01060000
EXPANDED_RX_END = 0x03080000  # Leave 64 KiB below the replay's initial loader SP.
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


def runtime_layout(symbols, sp, rx, high, profile, wav_bytes):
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

    wav_ring = Span("WAV PCM ring", scratch.end - wav_bytes, scratch.end)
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
    rx_limit = EXPANDED_RX_END if profile in NATIVE_RX_LIMITS else STOCK_M0_END
    require(rx.end <= rx_limit < SYSRAM1_END, "player RX exceeds its address window")
    require(codec_guard.end <= STOCK_M33_DATA, "codec arena crosses recorded stock data")

    return stack_guard, stack, scratch, media_state, wav_ring, dma, arena, frame, ring, fat, usb, codec_guard


def native_arena_layout(frame, ring, fat, dma_bytes, input_bytes=None, irq_storage=None):
    if irq_storage is None:
        require(dma_bytes == NATIVE_DMA_BYTES, "unexpected native DMA, staging and timer size")
    else:
        # Two banks of three stereo blocks and four LLIs, a permanent zero
        # block and its LLI, two guards and the pinned IRQ/credit state.
        payload = 7 * 3840 + 9 * 24 + 64
        require(payload <= irq_storage <= payload + 256 and irq_storage % 4 == 0,
                "unexpected rolling DMA storage size")
        require(dma_bytes == irq_storage + NATIVE_DMA_BYTES - 2 * 3840,
                "unexpected rolling DMA, staging and timer size")
    require(input_bytes in (None, NATIVE_INPUT_BYTES), "unexpected native input size")
    input_bytes = input_bytes or 0
    native_dma = Span("Native DMA, staging and timer", frame.start, frame.start + dma_bytes)
    require(frame.contains(native_dma), "native DMA, staging and timer outside codec workspace")

    # menu/native.rs places Reserve directly after Scratch. The checked legacy
    # workspace and compressed ring together form the native prefix. Native
    # storage still uses FAT, so round the prefix down to whole stereo frames.
    require(frame.end == ring.start and ring.end == fat.start,
            "native PCM prefix must be contiguous through the FAT boundary")
    require(0 <= input_bytes < fat.start - native_dma.end, "native input outside codec workspace")
    frames, padding = divmod(fat.start - native_dma.end - input_bytes, NATIVE_PCM_FRAME_BYTES)
    reserve = Span("Native PCM reserve", native_dma.end, fat.start - input_bytes - padding)
    disjoint(native_dma, reserve, fat)
    return native_dma, reserve, frames, padding


def qualify(raw, profile=PLAYER_PROFILE):
    # Reuse packaging checks for PT_LOAD, vectors, writable sections, high
    # page location, and Cortex-M3 ISA. No packaging or deployment is performed.
    rx_bytes = elf_rx(raw, profile)
    elf = ELFFile(BytesIO(raw))
    symtab = elf.get_section_by_name(".symtab")
    require(symtab is not None and symtab["sh_type"] == "SHT_SYMTAB",
            "expected unstripped linker symbols")
    def value(name):
        matches = symtab.get_symbol_by_name(name) or []
        require(len(matches) == 1 and matches[0]["st_shndx"] != "SHN_UNDEF",
                f"expected one defined {name} symbol")
        return matches[0]["st_value"]

    symbols = {name: value(name) for name in SYMBOLS}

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

    native = bool(symtab.get_symbol_by_name("LIVE_NATIVE_RX_KIB"))
    wav_bytes = value("__native_wav_ring_size") if native else WAV_RING_BYTES
    spans = runtime_layout(symbols, sp, rx, high, profile, wav_bytes)
    stack_guard, stack, scratch, media, wav, dma, arena, frame, ring, fat, usb, codec_guard = spans
    low_end = max(span.end for span in allocated.values() if span != high)
    native_report = []
    stack_report = []
    irq = bool(symtab.get_symbol_by_name("ENGINE_IRQ"))
    if irq:
        process = Span("Core A Thread PSP", value("__engine_psp_floor"), value("__engine_psp_top"))
        require(native and value("ENGINE_IRQ") == 1 and
                (process.start, process.end) == (0x03008000, 0x0300a000),
                "unexpected IRQ player process stack")
        require(struct.unpack_from("<I", rx_bytes, 22 * 4)[0] == value("engine_dma_irq") and
                not symtab.get_symbol_by_name("txr2_irq"), "incorrect IRQ player vector 22")
        disjoint(stack_guard, stack, scratch, process, arena, codec_guard, rx)
        stack_report = [str(process), "Vector stack is reserved for Core A exceptions."]
    if native:
        require(value("LIVE_NATIVE_RX_KIB") * KIB == rx.size
                and value("LIVE_NATIVE_PROBE_PAGE") == high.start, "native proof layout disagreement")
        worker = Span("Native CAL worker reservation", value("__native_worker_start"),
                      value("__native_worker_end"))
        require(worker.start == HIGHRAM0_START and worker.end <= HIGHRAM0_END,
                "native worker reservation outside HIGHRAM0")
        disjoint(stack_guard, stack, scratch, arena, codec_guard, rx, worker)
        input_bytes = (value("__native_input_size")
                       if symtab.get_symbol_by_name("__native_input_size") else None)
        irq_storage = None
        if symtab.get_symbol_by_name("__native_irq_storage_size"):
            irq_storage = value("__native_irq_storage_size")
            require(value("__native_irq_scratch_size") == value("__native_dma_size"),
                    "rolling scratch symbol disagreement")
        native_dma, reserve, frames, padding = native_arena_layout(
            frame, ring, fat, value("__native_dma_size"), input_bytes, irq_storage)
        if input_bytes is None:
            input_report = [f"Native PCM reserve to FAT link cache gap {padding} B"]
        else:
            input_span = Span("Native compressed input", reserve.end, reserve.end + input_bytes)
            disjoint(native_dma, reserve, input_span, fat)
            input_report = [str(input_span), f"Native compressed input to FAT link cache gap {padding} B"]
        local_report = []
        has_mirror = bool(symtab.get_symbol_by_name("__cal_rx_base"))
        standard_irq = irq and profile == HARDWARE_PLAYER_PROFILE
        require(not standard_irq or has_mirror, "missing hardware IRQ CAL RX mirror")
        if has_mirror:
            local = Span("CAL RX mirror", value("__cal_rx_base"), value("__cal_rx_end"))
            source = Span("CAL RX mirror source", value("__cal_rx_source"), value("__cal_rx_limit"))
            require(source.start == rx.start and source.end == high.start
                    and source.size == local.size, "invalid CAL RX mirror source")
            require(CAL_RX_START <= local.start < local.end <= HIGHRAM1_END
                    and (local.start - source.start) % PAGE == 0, "CAL RX mirror outside HIGHRAM1")
            if standard_irq:
                require(local.start == CAL_RX_START and local.end == HIGHRAM1_END - PAGE,
                        "hardware IRQ CAL RX mirror must leave its final guard page")
            disjoint(stack_guard, stack, scratch, arena, codec_guard, rx, worker, local)
            local_report = [str(source), str(local)]
        native_report = [
            str(worker),
            *local_report,
            str(native_dma),
            f"{reserve}, {frames:,} stereo PCM24 frames at {NATIVE_PCM_FRAME_BYTES} B/frame",
            *input_report,
            "Native reserve bounds follow linked Scratch and input sizes and the FAT base.",
            "Native DMA and PCM reserve reuse the legacy workspace and compressed ring. "
            "USB and legacy playback require release of the native arena.",
        ]
    upper_bound = (
        f"Expanded standalone RX uses {rx.end - STOCK_M0_END:,} B beyond stock M0, "
        f"with {SYSRAM1_END - rx.end:,} B to the TRM SYSRAM1 end"
        if profile in NATIVE_RX_LIMITS else
        f"RX window remaining 0 B, with {STOCK_M0_END - rx.end:,} B to the recorded stock M0 end"
    )
    return [
        f"ELF SHA-256 {sha256(raw).hexdigest()}",
        str(rx),
        str(high),
        f"Low RX ends at {low_end:#010x} with {high.start - low_end:,} B to the high page",
        upper_bound,
        "No writable loaded or allocated sections",
        *(str(span) for span in spans),
        *stack_report,
        *native_report,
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
    parser.add_argument("--profile", choices=PLAYER_RX_LIMITS, default=PLAYER_PROFILE)
    args = parser.parse_args()
    try:
        report = qualify(read(args.elf, 32 * 1024 * 1024), args.profile)
    except (ELFError, OSError, ValueError) as error:
        parser.exit(1, f"Memory qualification failed: {error}\n")
    print("\n".join([str(args.elf), *report, "PASS: offline player memory layout"]))


if __name__ == "__main__":
    main()
