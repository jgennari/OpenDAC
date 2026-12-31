//! Regression tests for the player memory checker.

use opendac_xtask::memory::*;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

fn symbols() -> BTreeMap<String, u64> {
    [
        ("PLAYER_PROFILE", 1u64),
        ("__stack_floor", 0x0300_3000),
        ("__scratch", 0x0300_4000),
        ("__player_cache_start", 0x0300_7000),
        ("__player_cache_end", 0x0300_7FE0),
        ("__pcm_blocks", 0x0300_4000),
        ("__pcm_end", 0x0300_4800),
        ("__engine_psp_floor", 0x0300_8000),
        ("__engine_psp_top", 0x0300_a000),
        ("__crash_base", 0x0300_a000),
        ("__crash_stack_top", 0x0300_b000),
        ("__reserved_ram_start", 0x0300_b000),
        ("__reserved_ram_end", 0x0301_0000),
        ("__catalog_start", 0x0103_f000),
        ("__catalog_end", 0x0105_f000),
        ("__foreground_start", 0x0304_e000),
        ("__foreground_end", 0x0305_0000),
        ("__foreground_used", 2048),
        ("__flac_frame", 0x0301_0000),
        ("__flac_ring", 0x0301_9400),
        ("__flac_fat", 0x0302_1400),
        ("__flac_end", 0x0302_1C00),
        ("__usb_work", 0x0301_0000),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_string(), value))
    .collect()
}

fn check_layout(symbols: &BTreeMap<String, u64>) -> Result<Vec<Span>, String> {
    let rx = Span::new("RX image", 0x0305_0000, 0x0308_8000).unwrap();
    let high = Span::new("High page", 0x0308_7000, 0x0308_8000).unwrap();
    runtime_layout(symbols, 0x0300_4000, &rx, &high)
}

fn span<'a>(spans: &'a [Span], name: &str) -> &'a Span {
    spans.iter().find(|span| span.name == name).unwrap()
}

#[test]
fn adjacent_regions_and_intentional_overlays() {
    let spans = check_layout(&symbols()).unwrap();
    assert_eq!(span(&spans, "Stack").end, span(&spans, "Scratch").start);
    let media = span(&spans, "Media and PCM state budget");
    let cache = span(&spans, "Player listing cache");
    let marker = span(&spans, "CAL diagnostic marker");
    assert_eq!(
        (cache.start, cache.end, cache.size()),
        (0x0300_7000, 0x0300_7fe0, 4064)
    );
    assert_eq!(media.end, cache.start);
    assert_eq!(
        (marker.start, marker.end),
        (cache.end, span(&spans, "Scratch").end)
    );
    assert_eq!(marker.size(), 32);
    assert!(span(&spans, "FLAC/MP3 workspace").contains(span(&spans, "USB DAC/File workspace")));
    assert!(span(&spans, "Scratch").contains(span(&spans, "Inactive diagnostic PCM pool")));
}

#[test]
fn foreground_arena_is_exactly_eight_kib_before_rx() {
    let spans = check_layout(&symbols()).unwrap();
    let arena = span(&spans, "Foreground arena");
    assert_eq!(
        (arena.start, arena.end, arena.size()),
        (0x0304_e000, 0x0305_0000, 8192)
    );
}

#[test]
fn foreground_arena_rejects_invalid_bounds_and_usage() {
    for (name, value, expected) in [
        (
            "__foreground_start",
            0x0304_3fe0,
            "unexpected foreground arena bounds",
        ),
        (
            "__foreground_end",
            0x0305_0020,
            "Foreground arena overlaps RX image",
        ),
        (
            "__foreground_start",
            0x0304_e004,
            "unexpected foreground arena bounds",
        ),
        (
            "__foreground_end",
            0x0304_e000,
            "invalid Foreground arena range",
        ),
        ("__foreground_used", 0, "invalid foreground arena usage"),
        ("__foreground_used", 8193, "invalid foreground arena usage"),
    ] {
        let mut changed = symbols();
        changed.insert(name.to_string(), value);
        let error = check_layout(&changed).unwrap_err();
        assert!(error.contains(expected), "{name}: {error}");
    }
    for name in [
        "__foreground_start",
        "__foreground_end",
        "__foreground_used",
    ] {
        let mut changed = symbols();
        changed.remove(name);
        assert_eq!(
            check_layout(&changed).unwrap_err(),
            format!("missing linker symbol {name}")
        );
    }
}

#[test]
fn reserved_ram_abuts_crash_and_codec() {
    let spans = check_layout(&symbols()).unwrap();
    let reserved = span(&spans, "Reserved RAM");
    let crash = span(&spans, "Crash workspace");
    assert_eq!(
        (reserved.start, reserved.end, reserved.size()),
        (0x0300_b000, 0x0301_0000, 20 * KIB)
    );
    assert_eq!(reserved.start, crash.end);
    assert_eq!(reserved.end, span(&spans, "Codec arena").start);
    assert_eq!(reserved.end, span(&spans, "USB DAC/File workspace").start);
}

#[test]
fn reserved_ram_rejects_shifted_and_overlapping_bounds() {
    for (name, value, expected) in [
        (
            "__reserved_ram_start",
            0x0300_a000,
            "Crash workspace overlaps",
        ),
        (
            "__reserved_ram_start",
            0x0300_c000,
            "unexpected reserved RAM bounds",
        ),
        (
            "__reserved_ram_end",
            0x0300_f000,
            "unexpected reserved RAM bounds",
        ),
        ("__reserved_ram_end", 0x0301_1000, "overlaps Codec arena"),
        (
            "__reserved_ram_end",
            0x0300_b000,
            "invalid Reserved RAM range",
        ),
        ("__crash_base", 0x0300_9fe0, "Core A Thread PSP overlaps"),
        ("__crash_stack_top", 0x0300_b020, "Crash workspace overlaps"),
        (
            "__crash_stack_top",
            0x0300_afe0,
            "unexpected crash workspace bounds",
        ),
        (
            "__engine_psp_top",
            0x0300_9fe0,
            "unexpected process stack bounds",
        ),
        ("__engine_psp_floor", 0x0300_7fe0, "Scratch overlaps"),
        (
            "__usb_work",
            0x0300_ffe0,
            "USB overlay outside codec workspace",
        ),
    ] {
        let mut changed = symbols();
        changed.insert(name.to_string(), value);
        let error = check_layout(&changed).unwrap_err();
        assert!(error.contains(expected), "{name}: {error}");
    }
}

#[test]
fn reserved_ram_requires_complete_symbol_bounds() {
    for name in [
        "__reserved_ram_start",
        "__reserved_ram_end",
        "__crash_base",
        "__crash_stack_top",
        "__engine_psp_floor",
        "__engine_psp_top",
    ] {
        let mut changed = symbols();
        changed.remove(name);
        let error = check_layout(&changed).unwrap_err();
        assert!(
            error.contains(&format!("missing linker symbol {name}")),
            "{error}"
        );
    }
}

#[test]
fn catalog_bounds_and_guards() {
    let spans = check_layout(&symbols()).unwrap();
    let catalog = span(&spans, "Mount catalog");
    assert_eq!(
        (catalog.start, catalog.end, catalog.size()),
        (0x0103_f000, 0x0105_f000, 128 * KIB)
    );
    assert_eq!(0x0106_0000 - catalog.end, 4 * KIB);
    for (name, value) in [
        ("__catalog_start", 0x0302_3000),
        ("__catalog_start", 0x0302_5000),
        ("__catalog_end", 0x0304_3000),
        ("__catalog_end", 0x0305_0000),
    ] {
        let mut changed = symbols();
        changed.insert(name.into(), value);
        assert!(
            check_layout(&changed).unwrap_err().contains("catalog"),
            "{name}"
        );
    }
    for name in ["__catalog_start", "__catalog_end"] {
        let mut changed = symbols();
        changed.remove(name);
        assert!(check_layout(&changed).unwrap_err().contains(name));
    }
}

#[test]
fn native_reserve_reuses_legacy_workspace_without_touching_fat() {
    let spans = check_layout(&symbols()).unwrap();
    let frame = span(&spans, "FLAC/MP3 workspace");
    let ring = span(&spans, "Compressed PCM ring");
    let fat = span(&spans, "FAT link cache");
    let (dma, reserve, frames, padding) =
        native_arena_layout(frame, ring, fat, 11_532, None, None).unwrap();
    assert_eq!((dma.start, dma.end), (0x0301_0000, 0x0301_2D0C));
    assert_eq!((reserve.start, reserve.end), (dma.end, 0x0302_13FC));
    assert!(reserve.start < ring.start);
    assert_eq!(fat.start - reserve.end, 4);
    assert_eq!((frames, padding), (7390, 4));
}

#[test]
fn native_readahead_uses_only_its_share_of_the_reserve() {
    let spans = check_layout(&symbols()).unwrap();
    let fat = span(&spans, "FAT link cache");
    let (dma, reserve, frames, padding) = native_arena_layout(
        span(&spans, "FLAC/MP3 workspace"),
        &span(&spans, "Compressed PCM ring").clone(),
        fat,
        31_116,
        Some(8192),
        Some(27_264),
    )
    .unwrap();
    assert_eq!((dma.start, dma.end), (0x0301_0000, 0x0301_798C));
    assert_eq!((reserve.start, reserve.end), (dma.end, 0x0301_F3FC));
    assert_eq!((frames, padding), (5224, 4));
    assert_eq!(fat.start - reserve.end, 8192 + padding);
}

#[test]
fn native_dma_size_drift_is_rejected() {
    let spans = check_layout(&symbols()).unwrap();
    for input_bytes in [None, Some(2048)] {
        for dma_bytes in [0u64, 11_528, 11_536, 37 * 1024] {
            let result = native_arena_layout(
                span(&spans, "FLAC/MP3 workspace"),
                span(&spans, "Compressed PCM ring"),
                span(&spans, "FAT link cache"),
                dma_bytes,
                input_bytes,
                None,
            );
            let error = result.unwrap_err();
            assert!(
                error.contains("unexpected native DMA")
                    || error.contains("rolling scratch symbol disagreement"),
                "{error}"
            );
        }
    }
}

#[test]
fn native_input_size_drift_is_rejected() {
    let spans = check_layout(&symbols()).unwrap();
    for input_bytes in [-1i64, 0, 2040, 2056, 4096, 8184, 8200, 128 * 1024] {
        let input = input_bytes as u64;
        let error = native_arena_layout(
            span(&spans, "FLAC/MP3 workspace"),
            span(&spans, "Compressed PCM ring"),
            span(&spans, "FAT link cache"),
            11_532,
            Some(input),
            None,
        )
        .unwrap_err();
        assert!(error.contains("unexpected native input size"), "{error}");
    }
}

#[test]
fn overlaps_and_profile_drift() {
    for (name, value, expected) in [
        ("PLAYER_PROFILE", 0u64, "profile marker"),
        ("__stack_floor", 0x0300_2FFC, "guard page overlaps Stack"),
        ("__scratch", 0x0300_3FFC, "Stack overlaps Scratch"),
        (
            "__player_cache_start",
            0x0300_6FE0,
            "player cache must fill",
        ),
        ("__player_cache_end", 0x0300_7FC0, "player cache must fill"),
        ("__player_cache_end", 0x0300_8000, "player cache must fill"),
        ("__flac_frame", 0x0300_7FE0, "Scratch overlaps Codec arena"),
        (
            "__flac_end",
            0x0302_1C20,
            "Codec arena overlaps Codec page tail",
        ),
        (
            "__flac_ring",
            0x0301_93E0,
            "codec workspace, ring or FAT partition",
        ),
        (
            "__flac_fat",
            0x0302_1420,
            "codec workspace, ring or FAT partition",
        ),
        (
            "__usb_work",
            0x0301_93E0,
            "USB overlay outside codec workspace",
        ),
        ("__pcm_end", 0x0300_6020, "diagnostic PCM pool moved"),
    ] {
        let mut changed = symbols();
        changed.insert(name.to_string(), value);
        let error = check_layout(&changed).unwrap_err();
        assert!(error.contains(expected), "{name}: {error}");
    }
}

#[test]
fn missing_player_cache_bound_is_rejected() {
    let mut changed = symbols();
    changed.remove("__player_cache_end");
    let error = check_layout(&changed).unwrap_err();
    assert!(
        error.contains("missing linker symbol __player_cache_end"),
        "{error}"
    );
}

#[test]
fn missing_cache_cannot_select_a_legacy_ring() {
    let mut missing = symbols();
    missing.remove("__player_cache_start");
    missing.remove("__player_cache_end");
    assert!(
        check_layout(&missing)
            .unwrap_err()
            .contains("missing linker symbol __player_cache_start")
    );
}

#[test]
fn high_page_must_end_at_rx_end() {
    let rx = Span::new("RX image", 0x0305_0000, 0x0308_8000).unwrap();
    let high = Span::new("High page", 0x0308_6FFC, 0x0308_7FFC).unwrap();
    let error = runtime_layout(&symbols(), 0x0300_4000, &rx, &high).unwrap_err();
    assert!(error.contains("last RX page"), "{error}");
}

#[test]
fn non_elf_exits_with_failure() {
    let root = std::env::temp_dir().join(format!("opendac-xtask-memory-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let invalid = root.join("invalid.elf");
    fs::write(&invalid, b"not an ELF").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_opendac-xtask"))
        .arg("verify-memory")
        .arg(&invalid)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Memory qualification failed"));
    assert!(output.stdout.is_empty());
    let _ = fs::remove_dir_all(&root);
}

fn grouped(count: u32) -> String {
    format!("{},{:03}", count / 1000, count % 1000)
}

#[test]
fn optional_linked_elf_qualifies() {
    let root = opendac_xtask::util::root_dir();
    let elf = std::env::var("PLAYER_MEMORY_TEST_ELF")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| opendac_xtask::player::default_elf(&root));
    let profile =
        std::env::var("PLAYER_MEMORY_TEST_PROFILE").unwrap_or_else(|_| "player".to_string());
    if Path::new(&elf).is_file() {
        let raw = fs::read(&elf).unwrap();
        let report = qualify(&raw, &profile).unwrap().join("\n");
        assert!(report.contains("No writable loaded or allocated sections"));
        assert!(report.contains("Foreground arena: [0x0304e000, 0x03050000) (8,192 B)"));
        assert!(report.contains("Foreground arena "));
        assert!(report.contains("retained bytes free"));
        assert!(report.contains("Player listing cache: [0x03007000, 0x03007fe0) (4,064 B)"));
        assert!(report.contains("CAL diagnostic marker: [0x03007fe0, 0x03008000) (32 B)"));
        assert!(report.contains("Core A Thread PSP: [0x03008000, 0x0300a000) (8,192 B)"));
        assert!(report.contains("Hardware pending"));

        let elf = opendac_xtask::elf::Elf::parse(&raw).unwrap();
        if elf.has_symbol("__native_peq_size") {
            let value = |name| elf.symbols_named(name)[0].value;
            let dma = value("__native_dma_size");
            let peq = value("__native_peq_size");
            let input = value("__native_input_size");
            let start = value("__flac_frame") + dma;
            let available = value("__flac_fat") - input - start;
            let frames = available / 6;
            let bytes = frames * 6;
            let end = start + bytes;
            let padding = available - bytes;
            assert!(peq != 0 && peq < dma);
            assert!(frames >= 4_800);
            assert!(report.contains(&format!("Native PCM reserve: [{start:#010x}, {end:#010x})")));
            assert!(report.contains(&format!(
                "{} stereo PCM24 frames at 6 B/frame",
                grouped(frames),
            )));
            assert!(report.contains(&format!(
                "Native compressed input to FAT link cache gap {padding} B"
            )));
            if elf.has_symbol("__cal_abi_version") && value("__cal_abi_version") == 2 {
                assert!(report.contains("Native CAL worker reservation: [0x01000000, 0x0100dc00)"));
                // ELF32 symbol st_value follows its 4-byte string-table index.
                let worker_end = elf.symbols_named("__native_worker_end")[0].entry_offset + 4;
                for invalid_end in [0x0100_d400u32, 0x0100_e000] {
                    let mut wrong = raw.clone();
                    wrong[worker_end..worker_end + 4].copy_from_slice(&invalid_end.to_le_bytes());
                    assert!(
                        qualify(&wrong, &profile)
                            .unwrap_err()
                            .contains("native PEQ worker reservation")
                    );
                }
            }
        } else {
            assert!(report.contains("Native PCM reserve: [0x0301798c, 0x0301f3fc)"));
            assert!(report.contains("5,224 stereo PCM24 frames at 6 B/frame"));
            assert!(report.contains("Native compressed input to FAT link cache gap 4 B"));
        }
        let start = elf.symbols_named("__reserved_ram_start");
        let end = elf.symbols_named("__reserved_ram_end");
        let reserved = "Reserved RAM: [0x0300b000, 0x03010000) (20,480 B)";
        assert!(report.contains(reserved));
        assert!(report.contains("Crash workspace: [0x0300a000, 0x0300b000) (4,096 B)"));
        let mut missing = raw.clone();
        for bound in [&start[0], &end[0]] {
            missing[bound.entry_offset..bound.entry_offset + 4].fill(0);
            assert!(
                qualify(&missing, &profile)
                    .unwrap_err()
                    .contains("expected one defined __reserved_ram_start")
            );
        }
    }
}

#[test]
fn span_formatting_matches_reports() {
    let span = Span::new("Scratch", 0x0300_4000, 0x0300_8000).unwrap();
    assert_eq!(
        span.to_string(),
        "Scratch: [0x03004000, 0x03008000) (16,384 B)"
    );
}
