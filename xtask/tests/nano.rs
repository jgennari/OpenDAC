//! Synthetic slot tests and integration checks against linked players.

use opendac::nano_layout::Target;
use opendac::nano_layout::compatibility::{
    self, DIAGNOSTIC_FLAC_RX96, DIAGNOSTIC_RX32, DIAGNOSTIC_RX64,
};
use opendac_xtask::nano::*;
use std::fs;
use std::process::{Command, Output};

fn synthetic() -> Vec<u8> {
    let mut words = vec![0x0300_4000u32];
    words.extend(std::iter::repeat_n(0x0305_0401u32, 255));
    for index in [7, 8, 9, 10, 13] {
        words[index] = 0;
    }
    let mut out = Vec::new();
    for word in words {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&[0xfe, 0xe7]);
    out
}

fn ljust(data: &[u8], len: usize) -> Vec<u8> {
    let mut out = data.to_vec();
    out.resize(len, 0);
    out
}

fn word_at(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn put_word(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

// Encode a saved slot independently of the active writer. Deliberately permits
// malformed lengths so the compatibility reader's checks can be exercised.
fn saved_slot(rx: &[u8], profile: &str) -> Vec<u8> {
    let mut slot = vec![0; SLOT];
    let end = (CODE + rx.len() + 3) & !3;
    let mirror = (end + 0x3fff) & !0x3fff;
    for (offset, value) in [
        (0, 0x0101_2000),
        (0xc, 0x7654_3210),
        (0x50, 4),
        (0x54, 0x200),
        (0x5c, 0x200),
        (0x64, 0x200),
        (0x6c, 0x200),
        (0x70, (end - TABLE) as u32),
        (0x19c, 1),
        (0x1f4, mirror as u32),
        (0x200, BASE),
        (0x204, 1),
        (0x208, BASE + 0x200),
        (0x20c, BASE),
        (0x210, rx.len() as u32),
        (0x214, BASE + (end - TABLE) as u32),
        (0x218, BASE),
        (0x220, SP),
    ] {
        put_word(&mut slot, offset, value);
    }
    slot[0x10..0x18].copy_from_slice(b"Rockchip");
    slot[0x1f8..TABLE].copy_from_slice(b"RKnanoFW");
    slot.copy_within(..TABLE, mirror);
    slot[CODE..CODE + rx.len()].copy_from_slice(rx);
    replace_slot_label(&mut slot, &format!("EchoLab {profile}"));
    slot
}

#[test]
fn round_trip_and_layout() {
    let rx = synthetic();
    let slot = saved_slot(&rx, "hello");
    assert_eq!(unpack(&slot, "hello").unwrap(), rx);
    assert_eq!(slot.len(), 11 * 1024 * 1024);
    assert_eq!(&slot[504..512], b"RKnanoFW");
    assert_eq!(word_at(&slot, 500), 0x4000);
    assert_eq!(&slot[..512], &slot[0x4000..0x4200]);
    assert_eq!(word_at(&slot, 108), 512);
    assert_eq!(word_at(&slot, 112), 0x604);
    let header_words: Vec<u32> = (0..10).map(|i| word_at(&slot, 512 + i * 4)).collect();
    assert_eq!(
        header_words,
        vec![
            0x0305_0000,
            1,
            0x0305_0200,
            0x0305_0000,
            1026,
            0x0305_0604,
            0x0305_0000,
            0,
            0x0300_4000,
            0
        ]
    );
    assert_eq!(&slot[1024..2050], rx.as_slice());
    for (start, end) in [(552usize, 1024usize), (2050, 0x4000), (0x4200, slot.len())] {
        assert!(slot[start..end].iter().all(|&byte| byte == 0));
    }
}

#[test]
fn loader_vectors_and_unused_descriptors() {
    let slot = saved_slot(&synthetic(), "hello");
    assert!(slot[0x228..0x268].iter().all(|&byte| byte == 0));
    assert_eq!(word_at(&slot, 0x218), BASE);
    let mut old = slot.clone();
    put_word(&mut old, 0x218, SP);
    assert!(unpack(&old, "hello").unwrap_err().contains("noncanonical"));
}

#[test]
fn saved_32_kib_slot_identity() {
    let rx = synthetic();
    let diagnostic = saved_slot(&rx, DIAGNOSTIC_RX32);
    assert_eq!(&diagnostic[48..60], b"EchoLab menu");
    assert_eq!(unpack(&diagnostic, DIAGNOSTIC_RX32).unwrap(), rx);
    assert!(unpack(&diagnostic, "hello").is_err());
    let hello = saved_slot(&rx, "hello");
    assert!(unpack(&hello, DIAGNOSTIC_RX32).is_err());
    assert!(pack(&rx, "invalid").is_err());
}

#[test]
fn diagnostic_profiles_are_distinct() {
    let rx = synthetic();
    for &(profile, _) in compatibility::DIAGNOSTIC_PROFILES {
        assert!(pack(&rx, profile).is_err());
        let slot = saved_slot(&rx, profile);
        let label = format!("EchoLab {profile}");
        assert_eq!(&slot[48..48 + label.len()], label.as_bytes());
        assert_eq!(unpack(&slot, profile).unwrap(), rx);
        for &(other, _) in compatibility::DIAGNOSTIC_PROFILES {
            if profile != other {
                assert!(
                    unpack(&slot, other).is_err(),
                    "{profile} decoded as {other}"
                );
            }
        }
    }
}

#[test]
fn max_rx() {
    let base = synthetic();
    let rx = ljust(&base, 16384);
    let slot = saved_slot(&rx, "hello");
    assert_eq!(word_at(&slot, 500), 0x8000);
    assert_eq!(unpack(&slot, "hello").unwrap(), rx);
    let mut too_big = rx.clone();
    too_big.extend_from_slice(&[0, 0]);
    assert!(unpack(&saved_slot(&too_big, "hello"), "hello").is_err());
}

#[test]
fn saved_32_kib_slot_has_its_own_rx_limit() {
    let base = synthetic();
    let rx = ljust(&base, 32 * 1024);
    let slot = saved_slot(&rx, DIAGNOSTIC_RX32);
    assert_eq!(unpack(&slot, DIAGNOSTIC_RX32).unwrap(), rx);
    let mut too_big = rx.clone();
    too_big.extend_from_slice(&[0, 0]);
    assert!(unpack(&saved_slot(&too_big, DIAGNOSTIC_RX32), DIAGNOSTIC_RX32).is_err());
}

#[test]
fn saved_64_kib_slot_round_trip_and_mirror_at_limit() {
    let rx = ljust(&synthetic(), 65536);
    let slot = saved_slot(&rx, DIAGNOSTIC_RX64);
    assert_eq!(unpack(&slot, DIAGNOSTIC_RX64).unwrap(), rx);
    let (layout_rx, mirror) = layout(&slot, 1).unwrap();
    assert_eq!(layout_rx, rx);
    assert_eq!(mirror, 0x14000);
    assert_eq!(&slot[..0x200], &slot[0x14000..0x14200]);
    let module: Vec<u32> = (0..8).map(|i| word_at(&slot, 0x208 + i * 4)).collect();
    assert_eq!(
        module,
        vec![
            0x0305_0200,
            0x0305_0000,
            65536,
            0x0306_0200,
            0x0305_0000,
            0,
            0x0300_4000,
            0
        ]
    );
    let mut damaged = slot.clone();
    damaged[0x141FF] ^= 1;
    assert!(
        unpack(&damaged, DIAGNOSTIC_RX64)
            .unwrap_err()
            .contains("mirror mismatch")
    );
}

#[test]
fn saved_64_kib_slot_bounds() {
    let rx = ljust(&synthetic(), (32 * 1024) + 2);
    let slot = saved_slot(&rx, DIAGNOSTIC_RX64);
    assert_eq!(unpack(&slot, DIAGNOSTIC_RX64).unwrap(), rx);
    assert!(
        unpack(&slot, DIAGNOSTIC_RX32)
            .unwrap_err()
            .contains("invalid diagnostic size")
    );
    for size in [65535usize, 65538] {
        let bad = ljust(&synthetic(), size);
        assert!(
            unpack(&saved_slot(&bad, DIAGNOSTIC_RX64), DIAGNOSTIC_RX64)
                .unwrap_err()
                .contains("invalid diagnostic size")
        );
    }
}

#[test]
fn flac_profile_ceiling_and_legacy_rejection() {
    let rx = ljust(&synthetic(), 96 * 1024);
    let slot = saved_slot(&rx, DIAGNOSTIC_FLAC_RX96);
    assert_eq!(unpack(&slot, DIAGNOSTIC_FLAC_RX96).unwrap(), rx);
    assert_eq!(layout(&slot, 1).unwrap().1, 0x1c000);
    let mut too_big = rx.clone();
    too_big.extend_from_slice(&[0, 0]);
    assert!(
        unpack(
            &saved_slot(&too_big, DIAGNOSTIC_FLAC_RX96),
            DIAGNOSTIC_FLAC_RX96
        )
        .unwrap_err()
        .contains("invalid diagnostic size")
    );
    assert!(
        unpack(&slot, DIAGNOSTIC_RX64)
            .unwrap_err()
            .contains("invalid diagnostic size")
    );
}

#[test]
fn stable_player_profiles_reject_wrong_targets_and_sizes() {
    for (target, other) in [
        (Target::Virtual, Target::Hardware),
        (Target::Hardware, Target::Virtual),
    ] {
        let profile = target.profile();
        let rx = ljust(&synthetic(), target.rx_bytes() as usize);
        let slot = pack(&rx, profile).unwrap();
        let label = format!("OpenDAC {profile}");
        assert_eq!(&slot[0x30..0x30 + label.len()], label.as_bytes());
        assert_eq!(unpack(&slot, profile).unwrap(), rx);
        assert!(pack(&rx, other.profile()).is_err());
        assert!(unpack(&slot, other.profile()).is_err());
        assert!(pack(&rx[..rx.len() - 2], profile).is_err());
        assert!(pack(&rx, compatibility::previous_profile(target)).is_err());
    }
}

fn nano_cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_opendac-xtask"))
        .arg("nano")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn cli_help_names_writable_profiles_and_default() {
    let result = nano_cli(&["--help"]);
    assert!(result.status.success());
    let help = String::from_utf8(result.stdout).unwrap();
    assert!(help.contains("pack <elf> [--profile virtual|hardware]"));
    assert!(help.contains("default profile is virtual"));
    assert!(help.contains("Unpack and verify also accept historical profiles"));
}

#[test]
fn cli_allows_historical_profiles_only_for_readers() {
    for profile in [compatibility::HARDWARE_PROFILE, DIAGNOSTIC_RX64] {
        for (action, error) in [
            ("pack", "invalid profile"),
            ("unpack", "missing slot"),
            ("verify", "expected slot and elf"),
        ] {
            let result = nano_cli(&[action, "--profile", profile]);
            assert_eq!(result.status.code(), Some(2));
            let stderr = String::from_utf8(result.stderr).unwrap();
            assert!(stderr.contains(error), "{action} {profile}: {stderr}");
        }
    }
}

fn replace_slot_label(slot: &mut [u8], label: &str) {
    let mirror = word_at(slot, 500) as usize;
    for offset in [0, mirror] {
        slot[offset + 0x30..offset + 0x50].fill(0);
        slot[offset + 0x30..offset + 0x30 + label.len()].copy_from_slice(label.as_bytes());
    }
}

#[test]
fn saved_player_slots_remain_readable() {
    for target in [Target::Virtual, Target::Hardware] {
        let rx = ljust(&synthetic(), target.rx_bytes() as usize);
        let mut slot = pack(&rx, target.profile()).unwrap();
        let previous = compatibility::previous_profile(target);
        replace_slot_label(&mut slot, &format!("EchoLab {}", target.profile()));
        assert_eq!(unpack(&slot, target.profile()).unwrap(), rx);
        replace_slot_label(&mut slot, &format!("EchoLab {previous}"));
        assert_eq!(unpack(&slot, previous).unwrap(), rx);
        assert_eq!(unpack(&slot, target.profile()).unwrap(), rx);
        let mirror = word_at(&slot, 500) as usize;
        slot[mirror + 0x30] ^= 1;
        assert!(unpack(&slot, target.profile()).is_err());
    }

    // The retired smaller hardware profile still requires explicit selection.
    let profile = compatibility::EARLY_HARDWARE_PROFILE;
    let bytes = ljust(&synthetic(), 184 * 1024);
    let slot = saved_slot(&bytes, profile);
    assert_eq!(
        unpack(&slot, compatibility::EARLY_HARDWARE_PROFILE).unwrap(),
        bytes
    );
    assert!(unpack(&slot, HARDWARE_PLAYER_PROFILE).is_err());
}

#[test]
fn invalid_slot() {
    let slot = saved_slot(&synthetic(), "hello");
    for offset in [
        0x10usize, 0x1F8, 0x1F4, 0x4000, 0x6C, 0x70, 0x200, 0x204, 0x208, 0x20C, 0x210, 0x214,
        0x218, 0x21C, 0x220, 0x224, 0x400, 0x404, 0x408, 0x41C, 0x900,
    ] {
        let mut damaged = slot.clone();
        damaged[offset] ^= 1;
        assert!(unpack(&damaged, "hello").is_err(), "offset {offset:#x}");
    }
    let mut damaged = slot.clone();
    damaged[slot.len() - 1] ^= 1;
    assert!(unpack(&damaged, "hello").is_err());
    assert!(unpack(&slot[..slot.len() - 1], "hello").is_err());
    let mut extended = slot.clone();
    extended.extend_from_slice(&[0; 4]);
    assert!(unpack(&extended, "hello").is_err());
}

#[test]
fn consistent_but_invalid_headers() {
    let slot = saved_slot(&synthetic(), "hello");
    for (offset, value) in [
        (0x10usize, 0u32),
        (0x70, 0xFFFF_FFFF),
        (0x70, 39),
        (0xCC, 512),
    ] {
        let mut damaged = slot.clone();
        put_word(&mut damaged, offset, value);
        let header = damaged[..512].to_vec();
        damaged[0x4000..0x4200].copy_from_slice(&header);
        assert!(unpack(&damaged, "hello").is_err(), "offset {offset:#x}");
    }
}

#[test]
fn bad_reset() {
    for reset in [0x0305_0009u32, 0x0305_0400, 0x0305_0403, 0xFFFF_FFFF] {
        let mut rx = synthetic();
        put_word(&mut rx, 4, reset);
        assert!(
            unpack(&saved_slot(&rx, "hello"), "hello").is_err(),
            "reset {reset:#x}"
        );
    }
}

#[test]
fn reference_is_pinned() {
    let slot = saved_slot(&synthetic(), "hello");
    assert!(reference(&slot).unwrap_err().contains("SHA-256"));
}

#[test]
fn output_boundary() {
    let root = std::env::temp_dir().join(format!("opendac-xtask-emit-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let target = root.join("target");
    fs::create_dir_all(&target).unwrap();
    let rx = synthetic();
    for path in [
        root.join("other.candidate"),
        target.join("hello.img"),
        target.join("sub/file.candidate"),
        target.join("../out.candidate"),
    ] {
        assert!(emit(&path, &rx, &target).is_err(), "{}", path.display());
    }
    let good = target.join("hello.candidate");
    emit(&good, &rx, &target).unwrap();
    assert_eq!(fs::read(&good).unwrap(), rx);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&good).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bounded_read_rejects_oversize() {
    let root = std::env::temp_dir().join(format!("opendac-xtask-read-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let path = root.join("input");
    fs::write(&path, b"abc").unwrap();
    assert_eq!(opendac_xtask::util::read_bounded(&path, 3).unwrap(), b"abc");
    assert!(
        opendac_xtask::util::read_bounded(&path, 2)
            .unwrap_err()
            .contains("bounded regular file")
    );
    let dir = root.join("dir");
    fs::create_dir(&dir).unwrap();
    assert!(opendac_xtask::util::read_bounded(&dir, 2).is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn optional_real_player_images() {
    let root = opendac_xtask::util::root_dir();
    let elf = std::env::var("PLAYER_MEMORY_TEST_ELF")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            opendac_xtask::player::default_elf(opendac::nano_layout::Target::Virtual, &root)
        });
    let profile =
        std::env::var("PLAYER_MEMORY_TEST_PROFILE").unwrap_or_else(|_| PLAYER_PROFILE.to_string());
    if elf.is_file() {
        let raw = fs::read(&elf).unwrap();
        let rx = elf_rx(&raw, &profile).unwrap();
        let slot = if PROFILES.contains(&profile.as_str()) {
            pack(&rx, &profile).unwrap()
        } else {
            saved_slot(&rx, &profile)
        };
        assert_eq!(unpack(&slot, &profile).unwrap(), raw_rx(&raw, &profile));
        assert_eq!(verify(&slot, &raw, &profile).unwrap(), rx);
        let mut damaged = slot.clone();
        damaged[CODE + rx.len() - 1] ^= 1;
        assert!(
            verify(&damaged, &raw, &profile)
                .unwrap_err()
                .contains("RX differs")
        );
        if is_native_profile(&profile) {
            check_hardware_marker_rejection(&raw);
        }
        for profiles in [
            &[PLAYER_PROFILE, compatibility::VIRTUAL_PROFILE][..],
            &[HARDWARE_PLAYER_PROFILE, compatibility::HARDWARE_PROFILE],
            &[compatibility::EARLY_HARDWARE_PROFILE],
        ] {
            for &other in profiles {
                if profiles.contains(&profile.as_str()) {
                    assert_eq!(elf_rx(&raw, other).unwrap(), rx, "{other}");
                } else {
                    assert!(elf_rx(&raw, other).is_err(), "accepted {other}");
                }
            }
        }
        let ph = first_load_offset(&raw);
        for offset in [
            16usize,
            18,
            24,
            ph,
            ph + 8,
            ph + 12,
            ph + 16,
            ph + 20,
            ph + 24,
        ] {
            let mut broken = raw.clone();
            broken[offset] ^= 1;
            assert!(elf_rx(&broken, &profile).is_err(), "offset {offset}");
        }
    }
    let hardware =
        opendac_xtask::player::default_elf(opendac::nano_layout::Target::Hardware, &root);
    if hardware.is_file() {
        let raw = fs::read(&hardware).unwrap();
        let rx = elf_rx(&raw, HARDWARE_PLAYER_PROFILE).unwrap();
        let slot = pack(&rx, HARDWARE_PLAYER_PROFILE).unwrap();
        assert_eq!(verify(&slot, &raw, HARDWARE_PLAYER_PROFILE).unwrap(), rx);
        check_hardware_marker_rejection(&raw);
    }
}

fn check_hardware_marker_rejection(raw: &[u8]) {
    let elf = opendac_xtask::elf::Elf::parse(raw).unwrap();
    let symbols = &elf.symtab.as_ref().unwrap().symbols;
    let rx = symbols
        .iter()
        .find(|s| s.name.ends_with("_RX_KIB"))
        .unwrap();
    let proof = symbols
        .iter()
        .find(|s| s.name.ends_with("_PROBE_PAGE"))
        .unwrap();
    let profile = HARDWARE_PLAYER_PROFILE;
    let mut mixed = raw.to_vec();
    let symtab = elf.section_by_name(".symtab").unwrap();
    let strtab = &elf.sections[symtab.link as usize];
    let name_start = strtab.offset as usize + word_at(raw, rx.entry_offset) as usize;
    let foreign = if rx.name.starts_with("PLAYER_") {
        b"LIVE_PLAYER".as_slice() // cleanup-guard: allow legacy rejection fixture
    } else {
        b"PLAYER_PROFILE".as_slice()
    };
    mixed[name_start..name_start + rx.name.len()].fill(0);
    mixed[name_start..name_start + foreign.len()].copy_from_slice(foreign);
    assert!(
        elf_rx(&mixed, profile)
            .unwrap_err()
            .contains("mixed player linker marker families")
    );

    for marker in [rx, proof] {
        let mut wrong_value = raw.to_vec();
        put_word(&mut wrong_value, marker.entry_offset + 4, marker.value + 1);
        assert!(
            elf_rx(&wrong_value, profile)
                .unwrap_err()
                .contains(&marker.name)
        );

        let mut undefined = raw.to_vec();
        undefined[marker.entry_offset + 14..marker.entry_offset + 16].fill(0);
        assert!(
            elf_rx(&undefined, profile)
                .unwrap_err()
                .contains(&marker.name)
        );

        let mut duplicate = raw.to_vec();
        let alias = symbols.iter().find(|s| s.name == "high_probe").unwrap();
        put_word(
            &mut duplicate,
            alias.entry_offset,
            word_at(raw, marker.entry_offset),
        );
        assert!(
            elf_rx(&duplicate, profile)
                .unwrap_err()
                .contains(&marker.name)
        );
    }
}

fn raw_rx(raw: &[u8], _profile: &str) -> Vec<u8> {
    let ph = first_load_offset(raw);
    let offset = word_at(raw, ph + 4) as usize;
    let size = word_at(raw, ph + 16) as usize;
    raw[offset..offset + size].to_vec()
}

fn first_load_offset(raw: &[u8]) -> usize {
    let phoff = word_at(raw, 28) as usize;
    let phentsize = u16::from_le_bytes([raw[42], raw[43]]) as usize;
    let phnum = u16::from_le_bytes([raw[44], raw[45]]) as usize;
    for index in 0..phnum {
        let base = phoff + index * phentsize;
        if word_at(raw, base) == 1 {
            return base;
        }
    }
    panic!("no PT_LOAD");
}
