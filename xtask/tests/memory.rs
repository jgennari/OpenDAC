//! Regression tests for the live-player memory checker.

use echolab_xtask::memory::*;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

fn symbols() -> BTreeMap<String, u64> {
    [
        ("LIVE_PLAYER", 1u64),
        ("__stack_floor", 0x0300_3000),
        ("__scratch", 0x0300_4000),
        ("__pcm_blocks", 0x0300_4000),
        ("__pcm_end", 0x0300_4800),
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

fn check_layout(symbols: &BTreeMap<String, u64>, wav_bytes: u64) -> Result<Vec<Span>, String> {
    let rx = Span::new("RX image", 0x0305_0000, 0x0307_6000).unwrap();
    let high = Span::new("High page", 0x0307_5000, 0x0307_6000).unwrap();
    runtime_layout(
        symbols,
        0x0300_4000,
        &rx,
        &high,
        "menu152-player",
        wav_bytes,
    )
}

fn span<'a>(spans: &'a [Span], name: &str) -> &'a Span {
    spans.iter().find(|span| span.name == name).unwrap()
}

#[test]
fn adjacent_regions_and_intentional_overlays() {
    let spans = check_layout(&symbols(), 8192).unwrap();
    assert_eq!(span(&spans, "Stack").end, span(&spans, "Scratch").start);
    assert_eq!(
        span(&spans, "Scratch").end,
        span(&spans, "WAV PCM ring").end
    );
    assert!(span(&spans, "FLAC/MP3 workspace").contains(span(&spans, "USB DAC/File workspace")));
    assert!(span(&spans, "Scratch").contains(span(&spans, "Inactive diagnostic PCM pool")));
}

#[test]
fn native_reserve_reuses_legacy_workspace_without_touching_fat() {
    let spans = check_layout(&symbols(), 4096).unwrap();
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
    assert_eq!(span(&spans, "WAV PCM ring").size(), 4096);
}

#[test]
fn native_readahead_uses_only_its_share_of_the_reserve() {
    let spans = check_layout(&symbols(), 4096).unwrap();
    let fat = span(&spans, "FAT link cache");
    let (dma, reserve, frames, padding) = native_arena_layout(
        span(&spans, "FLAC/MP3 workspace"),
        &span(&spans, "Compressed PCM ring").clone(),
        fat,
        11_532,
        Some(2048),
        None,
    )
    .unwrap();
    assert_eq!((dma.start, dma.end), (0x0301_0000, 0x0301_2D0C));
    assert_eq!((reserve.start, reserve.end), (dma.end, 0x0302_0BFC));
    assert_eq!((frames, padding), (7134, 4));
    assert_eq!(fat.start - reserve.end, 2048 + padding);
}

#[test]
fn native_dma_size_drift_is_rejected() {
    let spans = check_layout(&symbols(), 4096).unwrap();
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
    let spans = check_layout(&symbols(), 4096).unwrap();
    for input_bytes in [-1i64, 0, 2040, 2056, 4096, 128 * 1024] {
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
        ("LIVE_PLAYER", 0u64, "profile marker"),
        ("__stack_floor", 0x0300_2FFC, "guard page overlaps Stack"),
        ("__scratch", 0x0300_3FFC, "Stack overlaps Scratch"),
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
        let error = check_layout(&changed, 8192).unwrap_err();
        assert!(error.contains(expected), "{name}: {error}");
    }
}

#[test]
fn high_page_must_end_at_rx_end() {
    let rx = Span::new("RX image", 0x0305_0000, 0x0307_6000).unwrap();
    let high = Span::new("High page", 0x0307_4FFC, 0x0307_5FFC).unwrap();
    let error =
        runtime_layout(&symbols(), 0x0300_4000, &rx, &high, "menu152-player", 8192).unwrap_err();
    assert!(error.contains("last RX page"), "{error}");
}

#[test]
fn non_elf_exits_with_failure() {
    let root = std::env::temp_dir().join(format!("echolab-xtask-memory-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let invalid = root.join("invalid.elf");
    fs::write(&invalid, b"not an ELF").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_echolab-xtask"))
        .arg("verify-memory")
        .arg(&invalid)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Memory qualification failed"));
    assert!(output.stdout.is_empty());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn optional_linked_elfs_qualify() {
    let root = echolab_xtask::util::root_dir();
    let live = std::env::var("PLAYER_MEMORY_TEST_ELF")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| root.join("target/live-player-verify/thumbv7m-none-eabi/release/menu"));
    let profile = std::env::var("PLAYER_MEMORY_TEST_PROFILE")
        .unwrap_or_else(|_| "menu152-player".to_string());
    if Path::new(&live).is_file() {
        let raw = fs::read(&live).unwrap();
        let report = qualify(&raw, &profile).unwrap().join("\n");
        assert!(report.contains("No writable loaded or allocated sections"));
        if profile != "menu152-player" {
            assert!(report.contains("Expanded standalone RX"));
        } else {
            assert!(report.contains("RX window remaining 0 B"));
        }
        assert!(report.contains("Hardware pending"));
    }
    let hardware = root.join("target/hardware-player/thumbv7m-none-eabi/release/menu");
    if hardware.is_file() {
        let raw = fs::read(&hardware).unwrap();
        let report = qualify(&raw, "menu192-native").unwrap().join("\n");
        assert!(report.contains("Core A Thread PSP: [0x03008000, 0x0300a000) (8,192 B)"));
        assert!(report.contains("Native PCM reserve: [0x0301798c, 0x03020bfc)"));
        assert!(report.contains("4,686 stereo PCM24 frames"));
        assert!(report.contains("Native compressed input to FAT link cache gap 4 B"));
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
