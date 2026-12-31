//! Offline linked player ELF memory qualification.

use crate::elf::{Elf, SHF_ALLOC, SHN_UNDEF, SHT_SYMTAB};
use crate::nano::{BASE, PLAYER_PROFILE, SP, elf_rx, is_player_profile, require};
use crate::sha256::digest;
use crate::util::{commas, commas_i64, read_bounded};
use opendac::nano_layout as layout;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::Path;

pub const KIB: u64 = layout::KIB as u64;
pub const PAGE: u64 = layout::PAGE as u64;
pub const SCRATCH_BYTES: u64 = layout::SCRATCH_BYTES as u64;
const PLAYER_CACHE_SYMBOLS: [&str; 2] = ["__player_cache_start", "__player_cache_end"];
const RESERVED_RAM_SYMBOLS: [&str; 2] = ["__reserved_ram_start", "__reserved_ram_end"];
const FOREGROUND_SYMBOLS: [&str; 2] = ["__foreground_start", "__foreground_end"];
const FOREGROUND_USED: &str = "__foreground_used";
const CATALOG_SYMBOLS: [&str; 2] = ["__catalog_start", "__catalog_end"];
const CRASH_SYMBOLS: [&str; 2] = ["__crash_base", "__crash_stack_top"];
const PSP_SYMBOLS: [&str; 2] = ["__engine_psp_floor", "__engine_psp_top"];
pub const SCRATCH_MIN_GAP: u64 = 32;
pub const FRAME_BYTES: u64 = layout::CODEC_FRAME_BYTES as u64;
pub const COMPRESSED_RING_BYTES: u64 = layout::COMPRESSED_RING_BYTES as u64;
pub const FAT_BYTES: u64 = layout::FAT_BYTES as u64;
pub const USB_BYTES: u64 = layout::USB_BYTES as u64;
pub const NATIVE_DMA_BYTES: u64 = 11_532;
const PACKED_NATIVE_INPUT_BYTES: u64 = 8 * KIB;
const PACKED_NATIVE_PCM_FRAME_BYTES: u64 = 6;
pub const STOCK_M33_DATA: u64 = layout::STOCK_M33_DATA as u64;
pub const SYSRAM1_END: u64 = layout::SYSRAM1_END as u64;
pub const HIGHRAM0_START: u64 = layout::HIGHRAM0_START as u64;
pub const HIGHRAM0_END: u64 = layout::HIGHRAM0_END as u64;
pub const CAL_RX_START: u64 = layout::CAL_RX_BASE as u64;
pub const HIGHRAM1_END: u64 = layout::HIGHRAM1_END as u64;
pub const RX_END: u64 = layout::RX_END as u64;
pub const MIN_LOW_RX_FREE_BYTES: u64 = PAGE;
pub const PROOF_HASH: u32 = 0x8DB6_112E;

pub const SYMBOLS: &[&str] = &[
    "__stack_floor",
    "__scratch",
    "__pcm_blocks",
    "__pcm_end",
    "__flac_frame",
    "__flac_ring",
    "__flac_fat",
    "__flac_end",
    "__usb_work",
    "__vectors",
    "Reset",
    "high_probe",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub name: String,
    pub start: u64,
    pub end: u64,
}

impl Span {
    pub fn new(name: impl Into<String>, start: u64, end: u64) -> Result<Self, String> {
        let name = name.into();
        require(
            start < end && end <= 1 << 32,
            &format!("invalid {name} range"),
        )?;
        Ok(Self { name, start, end })
    }

    pub fn size(&self) -> u64 {
        self.end - self.start
    }

    pub fn contains(&self, other: &Span) -> bool {
        self.start <= other.start && other.end <= self.end
    }
}

impl fmt::Display for Span {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: [{:#010x}, {:#010x}) ({} B)",
            self.name,
            self.start,
            self.end,
            commas(self.size())
        )
    }
}

pub fn disjoint(spans: &[&Span]) -> Result<(), String> {
    let mut ordered: Vec<&Span> = spans.to_vec();
    ordered.sort_by_key(|span| span.start);
    for pair in ordered.windows(2) {
        require(
            pair[0].end <= pair[1].start,
            &format!("{} overlaps {}", pair[0].name, pair[1].name),
        )?;
    }
    Ok(())
}

fn symbol(symbols: &BTreeMap<String, u64>, name: &str) -> Result<u64, String> {
    symbols
        .get(name)
        .copied()
        .ok_or_else(|| format!("missing linker symbol {name}"))
}

fn span_from_symbols(
    symbols: &BTreeMap<String, u64>,
    name: &str,
    [start, end]: [&str; 2],
) -> Result<Span, String> {
    Span::new(name, symbol(symbols, start)?, symbol(symbols, end)?)
}

pub fn runtime_layout(
    symbols: &BTreeMap<String, u64>,
    sp: u64,
    rx: &Span,
    high: &Span,
) -> Result<Vec<Span>, String> {
    require(
        symbol(symbols, "PLAYER_PROFILE")? == 1,
        "missing player profile marker",
    )?;
    let stack = Span::new("Stack", symbol(symbols, "__stack_floor")?, sp)?;
    let scratch_start = symbol(symbols, "__scratch")?;
    let scratch = Span::new("Scratch", scratch_start, scratch_start + SCRATCH_BYTES)?;
    let arena = Span::new(
        "Codec arena",
        symbol(symbols, "__flac_frame")?,
        symbol(symbols, "__flac_end")?,
    )?;
    let stack_guard = Span::new(
        "Below-stack guard page",
        SP as u64 - 2 * PAGE,
        SP as u64 - PAGE,
    )?;
    let codec_guard = Span::new(
        "Codec page tail",
        layout::CODEC_END as u64,
        layout::CODEC_PAGE_END as u64,
    )?;
    disjoint(&[&stack_guard, &stack, &scratch, &arena, &codec_guard, rx])?;
    require(
        stack.size() == PAGE && scratch.start == sp && sp == SP as u64,
        "expected 4 KiB descending stack immediately below scratch",
    )?;
    require(
        arena.start == layout::CODEC_BASE as u64 && arena.end == codec_guard.start,
        "codec arena moved outside the player layout",
    )?;

    let [start, end] = PLAYER_CACHE_SYMBOLS;
    let cache = Span::new(
        "Player listing cache",
        symbol(symbols, start)?,
        symbol(symbols, end)?,
    )?;
    require(
        cache.start == scratch.end - layout::PLAYER_SCRATCH_TAIL_BYTES as u64
            && cache.size() == layout::PLAYER_CACHE_BYTES as u64
            && cache.end == scratch.end - layout::PLAYER_DIAGNOSTIC_MARKER_BYTES as u64,
        "player cache must fill the scratch tail up to the diagnostic marker",
    )?;
    let marker = Span::new("CAL diagnostic marker", cache.end, scratch.end)?;
    let media_state = Span::new("Media and PCM state budget", scratch.start, cache.start)?;
    let proc_start = symbol(symbols, "__pcm_blocks")?;
    let dma = Span::new(
        "Inactive diagnostic PCM pool",
        proc_start,
        symbol(symbols, "__pcm_end")?,
    )?;
    require(
        dma.start == scratch.start && dma.size() == 2 * 128 * 8 && media_state.contains(&dma),
        "diagnostic PCM pool moved outside scratch prefix",
    )?;

    let frame = Span::new(
        "FLAC/MP3 workspace",
        arena.start,
        symbol(symbols, "__flac_ring")?,
    )?;
    let ring = Span::new(
        "Compressed PCM ring",
        frame.end,
        symbol(symbols, "__flac_fat")?,
    )?;
    let fat = Span::new("FAT link cache", ring.end, arena.end)?;
    let usb_start = symbol(symbols, "__usb_work")?;
    let usb = Span::new("USB DAC/File workspace", usb_start, usb_start + USB_BYTES)?;
    require(
        (frame.size(), ring.size(), fat.size()) == (FRAME_BYTES, COMPRESSED_RING_BYTES, FAT_BYTES),
        "unexpected codec workspace, ring or FAT partition",
    )?;
    require(
        usb.start == frame.start && frame.contains(&usb),
        "USB overlay outside codec workspace",
    )?;
    for span in [&scratch, &dma, &frame, &ring, &fat, &usb, &cache] {
        require(
            span.start % 32 == 0,
            &format!("{} is not 32-byte aligned", span.name),
        )?;
    }
    require(
        rx.contains(high) && high.end == rx.end && high.size() == PAGE,
        "high page must occupy the last RX page",
    )?;
    require(
        rx.end <= RX_END && RX_END < SYSRAM1_END,
        "player RX exceeds its address window",
    )?;
    require(
        codec_guard.end <= STOCK_M33_DATA,
        "codec arena crosses recorded stock data",
    )?;
    let catalog = span_from_symbols(symbols, "Mount catalog", CATALOG_SYMBOLS)?;
    require(
        (catalog.start, catalog.end) == (layout::CATALOG_BASE as u64, layout::CATALOG_END as u64)
            && catalog.end + PAGE <= HIGHRAM1_END,
        "unexpected mount catalog bounds or gaps",
    )?;
    let reserved = span_from_symbols(symbols, "Reserved RAM", RESERVED_RAM_SYMBOLS)?;
    let crash = span_from_symbols(symbols, "Crash workspace", CRASH_SYMBOLS)?;
    let psp = span_from_symbols(symbols, "Core A Thread PSP", PSP_SYMBOLS)?;
    let foreground = span_from_symbols(symbols, "Foreground arena", FOREGROUND_SYMBOLS)?;
    disjoint(&[
        &scratch,
        &psp,
        &crash,
        &reserved,
        &arena,
        &codec_guard,
        &catalog,
        &foreground,
        rx,
    ])?;
    require(
        (foreground.start, foreground.end)
            == (
                layout::FOREGROUND_START as u64,
                layout::FOREGROUND_END as u64,
            )
            && foreground.end == rx.start,
        "unexpected foreground arena bounds",
    )?;
    require(
        (1..=foreground.size()).contains(&symbol(symbols, FOREGROUND_USED)?),
        "invalid foreground arena usage",
    )?;
    disjoint(&[&reserved, &usb])?;
    require(
        (psp.start, psp.end)
            == (
                layout::PROCESS_STACK_FLOOR as u64,
                layout::PROCESS_STACK_TOP as u64,
            ),
        "unexpected process stack bounds for reserved RAM",
    )?;
    require(
        (crash.start, crash.end) == (layout::CRASH_BASE as u64, layout::CRASH_BASE as u64 + PAGE),
        "unexpected crash workspace bounds for reserved RAM",
    )?;
    require(
        (reserved.start, reserved.end) == (0x0300_b000, 0x0301_0000)
            && reserved.start == crash.end
            && reserved.end == arena.start,
        "unexpected reserved RAM bounds",
    )?;
    let mut spans = vec![
        stack_guard,
        stack,
        scratch,
        media_state,
        cache,
        marker,
        crash,
        reserved,
    ];
    spans.extend([
        dma,
        arena,
        frame,
        ring,
        fat,
        usb,
        codec_guard,
        catalog,
        foreground,
    ]);
    Ok(spans)
}

pub fn native_arena_layout(
    frame: &Span,
    ring: &Span,
    fat: &Span,
    dma_bytes: u64,
    input_bytes: Option<u64>,
    irq_storage: Option<u64>,
) -> Result<(Span, Span, u64, u64), String> {
    native_arena_layout_with_peq(frame, ring, fat, dma_bytes, input_bytes, irq_storage, None)
}

fn native_arena_layout_with_peq(
    frame: &Span,
    ring: &Span,
    fat: &Span,
    dma_bytes: u64,
    input_bytes: Option<u64>,
    irq_storage: Option<u64>,
    peq_bytes: Option<u64>,
) -> Result<(Span, Span, u64, u64), String> {
    match irq_storage {
        None => require(
            dma_bytes == NATIVE_DMA_BYTES,
            "unexpected native DMA, staging and timer size",
        )?,
        Some(storage) => {
            let payload = 7 * 3840 + 9 * 24 + 64;
            require(
                payload <= storage && storage <= payload + 256 && storage % 4 == 0,
                "unexpected rolling DMA storage size",
            )?;
            let base = storage + NATIVE_DMA_BYTES - 2 * 3840;
            let expected = if let Some(peq) = peq_bytes {
                require(
                    peq != 0 && peq % 8 == 0 && input_bytes == Some(PACKED_NATIVE_INPUT_BYTES),
                    "unexpected local PEQ size or input layout",
                )?;
                base.next_multiple_of(8)
                    .checked_add(peq)
                    .ok_or("local PEQ size overflow")?
            } else {
                base
            };
            require(
                dma_bytes == expected,
                "unexpected rolling DMA, staging and timer size",
            )?;
        }
    }
    require(
        matches!(input_bytes, None | Some(2048 | PACKED_NATIVE_INPUT_BYTES)),
        "unexpected native input size",
    )?;
    let input_bytes = input_bytes.unwrap_or(0);
    let native_dma = Span::new(
        if peq_bytes.is_some() {
            "Native DMA, staging, timer and PEQ"
        } else {
            "Native DMA, staging and timer"
        },
        frame.start,
        frame.start + dma_bytes,
    )?;
    require(
        frame.contains(&native_dma),
        "native DMA, staging and timer outside codec workspace",
    )?;
    require(
        frame.end == ring.start && ring.end == fat.start,
        "native PCM prefix must be contiguous through the FAT boundary",
    )?;
    require(
        fat.start > native_dma.end && input_bytes < fat.start - native_dma.end,
        "native input outside codec workspace",
    )?;
    let available = fat.start - native_dma.end - input_bytes;
    let frame_bytes = if input_bytes == PACKED_NATIVE_INPUT_BYTES {
        PACKED_NATIVE_PCM_FRAME_BYTES
    } else {
        8
    };
    let frames = available / frame_bytes;
    if peq_bytes.is_some() {
        require(
            frames >= 4_800,
            "local PEQ leaves fewer than 4800 PCM frames",
        )?;
    }
    let padding = available % frame_bytes;
    let reserve = Span::new(
        "Native PCM reserve",
        native_dma.end,
        fat.start - input_bytes - padding,
    )?;
    disjoint(&[&native_dma, &reserve, fat])?;
    Ok((native_dma, reserve, frames, padding))
}

fn checked_value<'a>(elf: &'a Elf<'a>, name: &str) -> Result<u64, String> {
    let matches = elf.symbols_named(name);
    require(
        matches.len() == 1 && matches[0].shndx != SHN_UNDEF,
        &format!("expected one defined {name} symbol"),
    )?;
    Ok(matches[0].value as u64)
}

pub fn qualify(raw: &[u8], profile: &str) -> Result<Vec<String>, String> {
    qualify_with_headroom(raw, profile).map(|(report, _)| report)
}

/// Required free bytes in the contiguous suffix immediately before the proof page.
pub fn minimum_low_rx_free_bytes(_profile: &str) -> u64 {
    MIN_LOW_RX_FREE_BYTES
}

fn low_rx_free_bytes(low_end: u64, high_start: u64, profile: &str) -> Result<u64, String> {
    let free = high_start
        .checked_sub(low_end)
        .ok_or("low RX crosses the high page")?;
    let minimum = minimum_low_rx_free_bytes(profile);
    require(
        free >= minimum,
        &format!("{profile} low RX has {free} B before the high page, requires {minimum} B"),
    )?;
    Ok(free)
}

pub fn qualify_with_headroom(raw: &[u8], profile: &str) -> Result<(Vec<String>, u64), String> {
    let rx_bytes = elf_rx(raw, profile)?;
    let decoder = crate::split::module(raw)?;
    let elf = Elf::parse(raw)?;
    require(
        elf.section_by_name(".symtab")
            .is_some_and(|section| section.kind == SHT_SYMTAB),
        "expected unstripped linker symbols",
    )?;
    let mut symbols = BTreeMap::new();
    let [profile_marker, rx_marker, _] = crate::nano::player_markers(&elf)?;
    symbols.insert(
        "PLAYER_PROFILE".to_string(),
        checked_value(&elf, profile_marker)?,
    );
    for name in SYMBOLS {
        symbols.insert((*name).to_string(), checked_value(&elf, name)?);
    }
    let rx = Span::new("RX image", BASE as u64, BASE as u64 + rx_bytes.len() as u64)?;
    let loads: Vec<_> = elf
        .segments
        .iter()
        .filter(|segment| segment.kind == crate::elf::PT_LOAD)
        .collect();
    let extension = crate::split::extension(&elf)?;
    let load = loads
        .into_iter()
        .find(|load| load.vaddr == BASE)
        .ok_or("missing resident RX segment")?;
    let mut allocated: Vec<Span> = Vec::new();
    let mut names = HashSet::new();
    for section in &elf.sections {
        if section.flags & SHF_ALLOC != 0
            && section.size != 0
            && !extension.is_some_and(|(ext, _)| std::ptr::eq(ext, section))
        {
            let start = section.addr as u64;
            let span = Span::new(section.name.clone(), start, start + section.size as u64)?;
            let offset_matches =
                section.offset as i64 - load.offset as i64 == start as i64 - BASE as i64;
            require(
                rx.contains(&span) && offset_matches,
                &format!("{} file bytes disagree with its RX address", section.name),
            )?;
            require(
                names.insert(section.name.clone()),
                &format!("duplicate allocated section {}", section.name),
            )?;
            allocated.push(span);
        }
    }
    let allocated_refs: Vec<&Span> = allocated.iter().collect();
    disjoint(&allocated_refs)?;
    let vectors = allocated.iter().find(|span| span.name == ".vectors");
    let vector_symbol = symbol(&symbols, "__vectors")?;
    let vectors_ok = vectors.is_some_and(|vectors| {
        vectors.start == vector_symbol
            && vector_symbol == BASE as u64
            && vectors.size() == layout::VECTORS_BYTES as u64
    });
    require(vectors_ok, "unexpected linked vector table")?;
    let sp = u32::from_le_bytes([rx_bytes[0], rx_bytes[1], rx_bytes[2], rx_bytes[3]]) as u64;
    let reset = u32::from_le_bytes([rx_bytes[4], rx_bytes[5], rx_bytes[6], rx_bytes[7]]) as u64;
    require(
        reset == symbol(&symbols, "Reset")?,
        "Reset symbol disagrees with vector table",
    )?;
    let high_pos = allocated
        .iter()
        .position(|span| span.name == ".high_page")
        .ok_or("missing .high_page section")?;
    let high = allocated[high_pos].clone();
    require(
        symbol(&symbols, "high_probe")? == ((high.end - layout::PROBE_LEAF_BYTES as u64) | 1),
        "unexpected Thumb high_probe entry",
    )?;
    let mut checksum = 0x811C_9DC5u32;
    let high_start = (high.start - BASE as u64) as usize;
    let high_end = (high.end - BASE as u64) as usize;
    for byte in &rx_bytes[high_start..high_end] {
        checksum = (checksum ^ *byte as u32).wrapping_mul(0x0100_0193);
    }
    require(
        checksum == PROOF_HASH,
        "high-page bytes fail the firmware proof checksum",
    )?;

    let native = elf.has_symbol(rx_marker);
    for name in PLAYER_CACHE_SYMBOLS
        .into_iter()
        .chain(RESERVED_RAM_SYMBOLS)
        .chain(CATALOG_SYMBOLS)
        .chain(CRASH_SYMBOLS)
        .chain(PSP_SYMBOLS)
        .chain(FOREGROUND_SYMBOLS)
        .chain([FOREGROUND_USED])
    {
        symbols.insert(name.to_string(), checked_value(&elf, name)?);
    }
    let spans = runtime_layout(&symbols, sp, &rx, &high)?;
    let [
        stack_guard,
        stack,
        scratch,
        _,
        _,
        ..,
        _,
        arena,
        frame,
        ring,
        fat,
        usb,
        codec_guard,
        catalog,
        foreground,
    ] = spans.as_slice()
    else {
        return Err("internal span count mismatch".to_string());
    };
    let low_end = allocated
        .iter()
        .filter(|span| span.name != ".high_page")
        .map(|span| span.end)
        .max()
        .ok_or("missing allocated sections")?;
    let low_rx_free = low_rx_free_bytes(low_end, high.start, profile)?;
    let mut native_report: Vec<String> = Vec::new();
    let mut stack_report: Vec<String> = Vec::new();
    let irq = elf.has_symbol("ENGINE_IRQ");
    if irq {
        let process = Span::new(
            "Core A Thread PSP",
            checked_value(&elf, "__engine_psp_floor")?,
            checked_value(&elf, "__engine_psp_top")?,
        )?;
        require(
            native
                && checked_value(&elf, "ENGINE_IRQ")? == 1
                && (process.start, process.end)
                    == (
                        layout::PROCESS_STACK_FLOOR as u64,
                        layout::PROCESS_STACK_TOP as u64,
                    ),
            "unexpected IRQ player process stack",
        )?;
        let vector22 = u32::from_le_bytes([
            rx_bytes[22 * 4],
            rx_bytes[22 * 4 + 1],
            rx_bytes[22 * 4 + 2],
            rx_bytes[22 * 4 + 3],
        ]) as u64;
        require(
            vector22 == checked_value(&elf, "engine_dma_irq")? && !elf.has_symbol("txr2_irq"),
            "incorrect IRQ player vector 22",
        )?;
        disjoint(&[
            stack_guard,
            stack,
            scratch,
            &process,
            arena,
            codec_guard,
            catalog,
            &rx,
        ])?;
        stack_report = vec![
            process.to_string(),
            "Vector stack is reserved for Core A exceptions.".to_string(),
        ];
    }
    if native {
        let worker = Span::new(
            "Native CAL worker reservation",
            checked_value(&elf, "__native_worker_start")?,
            checked_value(&elf, "__native_worker_end")?,
        )?;
        require(
            worker.start == HIGHRAM0_START && worker.end <= HIGHRAM0_END,
            "native worker reservation outside HIGHRAM0",
        )?;
        if elf.has_symbol("__cal_abi_version") && checked_value(&elf, "__cal_abi_version")? >= 2 {
            require(
                worker.end == 0x0100_dc00,
                "native PEQ worker reservation must end at 0x0100dc00",
            )?;
        }
        disjoint(&[
            stack_guard,
            stack,
            scratch,
            arena,
            codec_guard,
            catalog,
            &rx,
            &worker,
        ])?;
        let input_bytes = if elf.has_symbol("__native_input_size") {
            Some(checked_value(&elf, "__native_input_size")?)
        } else {
            None
        };
        let irq_storage = if elf.has_symbol("__native_irq_storage_size") {
            let storage = checked_value(&elf, "__native_irq_storage_size")?;
            require(
                checked_value(&elf, "__native_irq_scratch_size")?
                    == checked_value(&elf, "__native_dma_size")?,
                "rolling scratch symbol disagreement",
            )?;
            Some(storage)
        } else {
            None
        };
        let peq_bytes = elf
            .has_symbol("__native_peq_size")
            .then(|| checked_value(&elf, "__native_peq_size"))
            .transpose()?;
        require(
            peq_bytes.is_none() || irq_storage.is_some(),
            "local PEQ requires rolling scratch layout",
        )?;
        let (native_dma, reserve, frames, padding) = native_arena_layout_with_peq(
            frame,
            ring,
            fat,
            checked_value(&elf, "__native_dma_size")?,
            input_bytes,
            irq_storage,
            peq_bytes,
        )?;
        let input_report = if let Some(input_bytes) = input_bytes {
            let input_span = Span::new(
                "Native compressed input",
                reserve.end,
                reserve.end + input_bytes,
            )?;
            disjoint(&[&native_dma, &reserve, &input_span, fat])?;
            vec![
                input_span.to_string(),
                format!("Native compressed input to FAT link cache gap {padding} B"),
            ]
        } else {
            vec![format!(
                "Native PCM reserve to FAT link cache gap {padding} B"
            )]
        };
        let mut local_report = Vec::new();
        let has_mirror = elf.has_symbol("__cal_rx_base");
        let standard_irq = irq && profile == PLAYER_PROFILE;
        require(!standard_irq || has_mirror, "missing IRQ CAL RX mirror")?;
        if has_mirror {
            let local = Span::new(
                "CAL RX mirror",
                checked_value(&elf, "__cal_rx_base")?,
                checked_value(&elf, "__cal_rx_end")?,
            )?;
            let source = Span::new(
                "CAL RX mirror source",
                checked_value(&elf, "__cal_rx_source")?,
                checked_value(&elf, "__cal_rx_limit")?,
            )?;
            require(
                source.size() == local.size()
                    && match &decoder {
                        Some(_) => {
                            standard_irq
                                && source.start == layout::CAL_RETAINED_BASE as u64
                                && source.size() == checked_value(&elf, "__cal_module_bytes")?
                                && source.end <= layout::CORE_A_EXTENSION_BASE as u64
                        }
                        None => source.start == rx.start && source.end == high.start,
                    },
                "invalid CAL RX mirror source",
            )?;
            let aligned = (local.start as i64 - source.start as i64).rem_euclid(PAGE as i64) == 0;
            require(
                CAL_RX_START <= local.start
                    && local.start < local.end
                    && local.end <= HIGHRAM1_END
                    && aligned,
                "CAL RX mirror outside HIGHRAM1",
            )?;
            if standard_irq {
                require(
                    local.start == CAL_RX_START
                        && local.end == CAL_RX_START + source.size()
                        && local.end <= HIGHRAM1_END - PAGE,
                    "hardware IRQ CAL RX mirror must leave its final guard page",
                )?;
            }
            disjoint(&[
                stack_guard,
                stack,
                scratch,
                arena,
                codec_guard,
                &rx,
                &worker,
                &local,
            ])?;
            local_report = vec![source.to_string(), local.to_string()];
            if let Some(bytes) = &decoder {
                let extension = Span::new(
                    "Core A RX extension",
                    layout::CORE_A_EXTENSION_BASE as u64,
                    layout::COMPANION_END as u64,
                )?;
                disjoint(&[
                    &source,
                    &extension,
                    codec_guard,
                    catalog,
                    foreground,
                    &rx,
                    &local,
                ])?;
                local_report.push(format!(
                    "{} ({} B used)",
                    extension,
                    checked_value(&elf, "__core_a_extension_used_end")? - extension.start,
                ));
                local_report.push(format!(
                    "Companion {} B, {} CAL bytes retained in place, {} retained bytes free, sha256={}",
                    bytes.len(),
                    source.size(),
                    extension.start - source.end,
                    digest(bytes)
                ));
            }
        }
        native_report.push(worker.to_string());
        native_report.extend(local_report);
        native_report.push(native_dma.to_string());
        native_report.push(format!(
            "{}, {} stereo PCM24 frames at {} B/frame",
            reserve,
            commas(frames),
            reserve.size() / frames
        ));
        native_report.extend(input_report);
        native_report.push(
            "Native reserve bounds follow linked Scratch and input sizes and the FAT base."
                .to_string(),
        );
        native_report.push(
            "Native DMA and PCM reserve reuse the legacy workspace and compressed ring. USB and legacy playback require release of the native arena.".to_string(),
        );
    }
    let upper_bound = format!(
        "RX ends at {:#010x} with {} B to the TRM SYSRAM1 end",
        rx.end,
        commas(SYSRAM1_END - rx.end)
    );
    let mut report = vec![
        format!("ELF SHA-256 {}", digest(raw)),
        rx.to_string(),
        high.to_string(),
        format!(
            "Low RX ends at {:#010x} with {} B to the high page (minimum {} B)",
            low_end,
            commas(low_rx_free),
            commas(minimum_low_rx_free_bytes(profile))
        ),
        upper_bound,
        "No writable loaded or allocated sections".to_string(),
    ];
    for span in &spans {
        report.push(span.to_string());
    }
    let used = symbol(&symbols, FOREGROUND_USED)?;
    report.push(format!(
        "Foreground arena {} B used, {} B free",
        commas(used),
        commas(foreground.size() - used)
    ));
    report.extend(stack_report);
    report.extend(native_report);
    report.extend([
        format!("Scratch compile-time minimum gap {SCRATCH_MIN_GAP} B between Media and PCM state"),
        format!(
            "Stack-to-scratch gap {} B. Stack use requires a workload.",
            commas(scratch.start - stack.end)
        ),
        format!("Scratch-to-codec gap {} B", commas(arena.start - scratch.end)),
        format!(
            "Codec partitions use the full arena. USB leaves {} B of the frame workspace unused.",
            commas(frame.end - usb.end)
        ),
        format!(
            "Codec end to recorded stock M33/M60 data base {} B ({} B after codec page tail)",
            commas_i64(STOCK_M33_DATA as i64 - arena.end as i64),
            commas_i64(STOCK_M33_DATA as i64 - codec_guard.end as i64)
        ),
        "Boot proof uses all scratch before Media, PCM state and the listing cache take ownership.".to_string(),
        "The diagnostic DMA pool is inactive in player and aliases the scratch prefix.".to_string(),
        "FLAC and MP3 share frame, compressed ring and FAT reservations one track at a time.".to_string(),
        "USB DAC and File share the frame prefix after local playback and SD close.".to_string(),
        "Hardware pending: standalone loader/cold boot, exclusive SRAM ownership and physical aliasing, stack high-water under real playback and USB, and SD/USB/I²S deadline margins.".to_string(),
    ]);
    Ok((report, low_rx_free))
}

pub fn cli(args: &[String]) -> i32 {
    let mut elf_path: Option<String> = None;
    let mut profile = PLAYER_PROFILE.to_string();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--profile" || arg.starts_with("--profile=") {
            let value = if let Some(value) = arg.strip_prefix("--profile=") {
                value.to_string()
            } else {
                index += 1;
                match args.get(index) {
                    Some(value) => value.clone(),
                    None => {
                        eprintln!("verify-memory: --profile requires a value");
                        return 2;
                    }
                }
            };
            if !is_player_profile(&value) {
                eprintln!("verify-memory: invalid profile {value:?}");
                return 2;
            }
            profile = value;
        } else if arg == "-h" || arg == "--help" {
            println!("usage: verify-memory <elf> [--profile player]");
            return 0;
        } else if arg.starts_with('-') {
            eprintln!("verify-memory: unknown option {arg}");
            return 2;
        } else if elf_path.is_none() {
            elf_path = Some(arg.clone());
        } else {
            eprintln!("verify-memory: unexpected argument {arg}");
            return 2;
        }
        index += 1;
    }
    let Some(elf_path) = elf_path else {
        eprintln!("verify-memory: missing elf");
        return 2;
    };
    let result = read_bounded(Path::new(&elf_path), 32 * 1024 * 1024)
        .and_then(|raw| qualify(raw.as_slice(), &profile));
    match result {
        Ok(report) => {
            let mut lines = vec![elf_path];
            lines.extend(report);
            lines.push("PASS: offline player memory layout".to_string());
            println!("{}", lines.join("\n"));
            0
        }
        Err(error) => {
            eprintln!("Memory qualification failed: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_rx_gate_uses_address_gap_and_minimum() {
        let high = u64::from(layout::PROOF_PAGE);
        assert_eq!(
            low_rx_free_bytes(high - MIN_LOW_RX_FREE_BYTES, high, PLAYER_PROFILE),
            Ok(MIN_LOW_RX_FREE_BYTES)
        );
        assert!(low_rx_free_bytes(high - MIN_LOW_RX_FREE_BYTES + 1, high, PLAYER_PROFILE).is_err());
        assert!(low_rx_free_bytes(high + 4, high, PLAYER_PROFILE).is_err());
    }
}
