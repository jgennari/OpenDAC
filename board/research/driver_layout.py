"""Check a menu ELF against the pinned Nano 1.6.0 stock RAM layout."""

import argparse
from dataclasses import dataclass
from hashlib import sha256
from io import BytesIO
from pathlib import Path
from struct import error as StructError

import capstone
from elftools.common.exceptions import ELFError
from elftools.elf.elffile import ELFFile

from board_map import file_offset, module, word
from trace_hooks import SLOT_DIGEST, Validator, manifest, read_slot

STACK_SIZE = 0x1000  # board/hello.ld; the ELF records only the top in its vectors.
SYSRAM_START, SYSRAM_END = 0x03000000, 0x03090000
# Decoded NandBoot2 sample extent documented in docs/loader-compat.md.
BOOT_SAMPLE_START, BOOT_SAMPLE_END = 0x0304A000, 0x0304E494
CANDIDATE_BASE = 0x03048800

# Conservative spans include selected literal pools, dispatch tables and padding.
# The full module checks below also cover stock code outside this inventory.
CODE = (
    ("codec startup and teardown, including pools", 0, 0x3E5E, 0x41D0),
    ("core clock and cache setup", 0, 0x4534, 0x4600),
    ("GPIO mux and I2C clock/pin helpers", 0, 0x4C94, 0x518C),
    ("I2C address helpers, IRQ handlers and pools", 0, 0x601A, 0x64E0),
    ("GPIO direction/latch and pointer literal", 0, 0x8F88, 0x9120),
    ("callback walk and DMA stop poll", 0, 0x99AE, 0x9B62),
    ("system power-off path", 0, 0x140C0, 0x14188),
    ("DAC register wrappers and rate entry", 0, 0x15518, 0x158DC),
    ("watchdog service and power-hold tail", 0, 0x158DC, 0x15AF0),
    ("short and long delays with pools", 0, 0x1920C, 0x19258),
    ("USB exit and relevant literals", 0, 0x19AC4, 0x19C44),
    ("stock IRQ vector install helper", 0, 0x1A3CC, 0x1A5F4),
    ("I2C open/close/TX/RX and pools", 0, 0x1C56C, 0x1CE9C),
    ("trace-stubbed logging entry", 0, 0x21DF8, 0x21DFA),
    ("GPIO base table for banks 0–2", 0, 0x22F68, 0x22F74),
    ("I2C1 base table word", 0, 0x2378C, 0x23790),
    ("startup call chain", 11, 0x6B2, 0x6EE),
    ("stream stop and dispatch", 33, 0x1CF4, 0x215A),
    ("audio startup path", 33, 0x234A, 0x23E0),
    ("audio exit callback and pool", 33, 0x2F80, 0x3024),
)

STATE = (
    ("stock I2C1 vector 0x2e", 0, "data", 0x030040B8, 4),
    ("DAC wrapper state and failure counter", 0, "data", 0x0300426C, 4),
    ("cached core clock Hz", 0, "bss", 0x03007CD8, 4),
    ("codec init guard", 0, "bss", 0x0300D0CC, 1),
    ("settings filter and gain", 0, "bss", 0x0300D3A8, 2),
    ("settings balance", 0, "bss", 0x0300D3B1, 1),
    ("M33 exit state store", 0, "bss", 0x0300D474, 4),
    ("M33 stop state", 0, "bss", 0x0300D7F0, 2),
    ("M33 stream guard", 0, "bss", 0x0300D85C, 2),
    ("callback list head", 0, "bss", 0x0300DC1C, 4),
    ("I2C address/status/divider state and I2C1 flag", 0, "bss", 0x0300E264, 6),
    ("M33 initialized callback record prefix", 33, "data", 0x0302315C, 0x14),
)


@dataclass(frozen=True)
class Span:
    name: str
    start: int
    end: int

    def __str__(self):
        return f"{self.name} [{self.start:#010x}, {self.end:#010x})"

    def overlap(self, other):
        start, end = max(self.start, other.start), min(self.end, other.end)
        if start < end:
            return Span("overlap", start, end)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def stock_ranges(slot):
    table = word(slot, 0x6C)
    ranges = {}
    for index in range(word(slot, table + 4)):
        load, base, size, data, ram, length, bss, bss_size = module(slot, index)
        for kind, start, width, source in (
            ("code", base, size, load), ("data", ram, length, data),
            ("bss", bss, bss_size, None),
        ):
            if not width:
                continue
            require(start + width <= 1 << 32, f"M{index} {kind} wraps")
            if source is not None:
                offset = file_offset(slot, source)
                require(0 <= offset <= len(slot) - width, f"M{index} {kind} source outside slot")
            ranges[index, kind] = Span(f"M{index} {kind}", start, start + width)
    return ranges


def stock_dependencies(slot, ranges):
    # Validates the selected call sites, literals, callback and MMIO table words.
    # The returned trace manifest includes instruction bytes, so do not emit it.
    manifest(slot, capstone)
    validator = Validator(slot, capstone)
    for index, offset, target in (
        (0, 0x419C, "@0:3e86"),
        (0, 0x15604, "@0:1c56c"),
        (0, 0x15628, "@0:1c794"),
        (0, 0x1C768, "@0:1a3cc"),
        (11, 0x6EA, "@0:4162"),
        (33, 0x23DC, "@0:4162"),
    ):
        validator.check(index, offset, f"bl {target}")
    for index, offset, value in (
        (0, 0x15538, 0x0300D164), (0, 0x1C764, 0x0305645F),
        (0, 0x645E, 0x0300E268), (0, 0x1A3E0, 0x03004000),
        (0, 0x19AEC, 0x0300DC1C), (33, 0x2F80, 0x0300D474),
        (33, 0x2FA6, 0x0300D7F0),
    ):
        validator.check_literal(index, offset, value)
    for label, index, start, end in CODE:
        owner = ranges[index, "code"]
        require(0 <= start < end <= owner.end - owner.start, f"{label} outside {owner.name}")
        yield Span(f"M{index} {label}", owner.start + start, owner.start + end)
    for label, index, kind, start, size in STATE:
        owner = ranges[index, kind]
        require(owner.start <= start < start + size <= owner.end, f"{label} outside {owner.name}")
        yield Span(f"M{index} {label}", start, start + size)


def menu_ranges(raw):
    elf = ELFFile(BytesIO(raw))
    require(elf.elfclass == 32 and elf.little_endian and
            elf["e_machine"] == "EM_ARM" and elf["e_type"] == "ET_EXEC",
            "expected a little-endian ARM ELF32 executable")
    loads = list(elf.iter_segments(type="PT_LOAD"))
    require(loads, "menu ELF has no PT_LOAD segments")
    spans = []
    for index, load in enumerate(loads):
        offset, filesz, memsz = (load[key] for key in ("p_offset", "p_filesz", "p_memsz"))
        require(filesz <= memsz and offset + filesz <= len(raw), "invalid PT_LOAD file extent")
        va, pa = load["p_vaddr"], load["p_paddr"]
        require(max(va, pa) + memsz <= 1 << 32, "PT_LOAD address wraps")
        if memsz:
            spans.append(Span(f"menu PT_LOAD {index} VMA", va, va + memsz))
        if filesz and pa != va:
            spans.append(Span(f"menu PT_LOAD {index} LMA (file bytes)", pa, pa + filesz))

    vectors = elf.get_section_by_name(".vectors")
    require(vectors is not None and vectors["sh_type"] == "SHT_PROGBITS" and
            vectors["sh_flags"] & 2 and vectors["sh_size"] >= 8,
            "expected a file-backed allocated .vectors section")
    address = vectors["sh_addr"]
    require(any(load["p_vaddr"] <= address and
                address + vectors["sh_size"] <= load["p_vaddr"] + load["p_filesz"] and
                vectors["sh_offset"] == load["p_offset"] + address - load["p_vaddr"]
                for load in loads), "menu vectors are outside the PT_LOAD file bytes")
    data = vectors.data()
    sp, reset = word(data, 0), word(data, 4)
    require(sp >= STACK_SIZE and sp % 8 == 0 and reset & 1 and reset == elf["e_entry"],
            "invalid menu initial SP or Reset vector")
    require(any(load["p_flags"] & 1 and load["p_vaddr"] <= (reset & ~1) <
                load["p_vaddr"] + load["p_filesz"] for load in loads),
            "Reset is outside executable PT_LOAD file bytes")
    return spans, Span("menu stack (linker reservation)", sp - STACK_SIZE, sp)


def report_intersections(menu, stock_spans):
    count = 0
    for left in menu:
        for right in stock_spans:
            common = left.overlap(right)
            if common:
                print(f"  {common} {left.name} with {right.name}")
                count += 1
    if not count:
        print("  none")
    return count


def report_candidate(loads, stock_spans):
    # Numerical example for this menu's single flat RX load. A new ELF must
    # actually be relinked and rechecked at the candidate address.
    if len(loads) != 1 or loads[0].start == CANDIDATE_BASE:
        return
    candidate = Span("candidate menu RX", CANDIDATE_BASE,
                     CANDIDATE_BASE + loads[0].end - loads[0].start)
    loader = Span("documented NandBoot2 sample body", BOOT_SAMPLE_START, BOOT_SAMPLE_END)
    print(f"Placement thought experiment: {candidate}")
    if not SYSRAM_START <= candidate.start < candidate.end <= SYSRAM_END:
        print("  exceeds SYSRAM")
    print("  Intersections with stock descriptors and sample loader:")
    report_intersections([candidate], [*stock_spans, loader])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("slot", type=Path, help="pinned local 1.6.0 slot-0.bin")
    parser.add_argument("menu_elf", type=Path, help="menu ELF with its .vectors section")
    args = parser.parse_args()
    try:
        slot = read_slot(args.slot)
        ranges = stock_ranges(slot)
        dependencies = list(stock_dependencies(slot, ranges))
        _, _, _, data_load, _, _, _, _ = module(slot, 0)
        stock_sp = word(slot, file_offset(slot, data_load))
        raw = args.menu_elf.read_bytes()
        loads, stack = menu_ranges(raw)
    except (OSError, ValueError, ELFError, StructError) as error:
        parser.error(str(error))

    print(f"Stock slot SHA-256 {SLOT_DIGEST}")
    print(f"Menu ELF SHA-256   {sha256(raw).hexdigest()}")
    for span in (*loads, stack):
        print(span)
    for (index, _), span in ranges.items():
        if index in (0, 11, 33, 36, 40, 60, 63):
            print(span)
    print(f"Stock initial SP {stock_sp:#010x} from M0 data vectors")
    shared_top = stack.end == stock_sp
    if shared_top:
        print("  Shared stack top: independently active descending stacks would alias.")
    print("Verified audio dependency ranges:")
    for span in dependencies:
        print(f"  {span}")
    print("Occupied stock descriptor intersections (includes all overlays):")
    count = report_intersections([*loads, stack], list(ranges.values()))
    print("Selected audio dependency intersections:")
    report_intersections([*loads, stack], dependencies)
    report_candidate(loads, list(ranges.values()))
    print("Result: conflict" if count or shared_top else "Result: no modeled conflict")
    return int(bool(count or shared_top))


if __name__ == "__main__":
    raise SystemExit(main())
