//! Synthetic slot tests and integration checks against linked players.

use echolab_xtask::nano::*;
use std::fs;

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

#[test]
fn round_trip_and_layout() {
    let rx = synthetic();
    let slot = pack(&rx, "hello").unwrap();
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
    let slot = pack(&synthetic(), "hello").unwrap();
    assert!(slot[0x228..0x268].iter().all(|&byte| byte == 0));
    assert_eq!(word_at(&slot, 0x218), BASE);
    let mut old = slot.clone();
    put_word(&mut old, 0x218, SP);
    assert!(unpack(&old, "hello").unwrap_err().contains("noncanonical"));
}

#[test]
fn menu_identity() {
    let rx = synthetic();
    let menu = pack(&rx, "menu").unwrap();
    assert_eq!(&menu[48..60], b"EchoLab menu");
    assert_eq!(unpack(&menu, "menu").unwrap(), rx);
    assert!(unpack(&menu, "hello").is_err());
    let hello = pack(&rx, "hello").unwrap();
    assert!(unpack(&hello, "menu").is_err());
    assert!(pack(&rx, "invalid").is_err());
}

#[test]
fn diagnostic_profiles_are_distinct() {
    let rx = synthetic();
    for profile in PROFILES {
        let slot = pack(&rx, profile).unwrap();
        let label = format!("EchoLab {profile}");
        assert_eq!(&slot[48..48 + label.len()], label.as_bytes());
        assert_eq!(unpack(&slot, profile).unwrap(), rx);
        for other in PROFILES {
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
    let slot = pack(&rx, "hello").unwrap();
    assert_eq!(word_at(&slot, 500), 0x8000);
    assert_eq!(unpack(&slot, "hello").unwrap(), rx);
    let mut too_big = rx.clone();
    too_big.push(0);
    assert!(pack(&too_big, "hello").is_err());
}

#[test]
fn live_menu_has_its_own_rx_limit() {
    let base = synthetic();
    let rx = ljust(&base, MENU_LIMIT);
    let slot = pack(&rx, "menu").unwrap();
    assert_eq!(unpack(&slot, "menu").unwrap(), rx);
    let mut too_big = rx.clone();
    too_big.extend_from_slice(&[0, 0]);
    assert!(pack(&too_big, "menu").is_err());
    for profile in PROFILES {
        if !matches!(
            *profile,
            "menu"
                | "menu64"
                | "menu96-flac"
                | "menu152-player"
                | "menu184-native"
                | "menu192-native"
        ) {
            assert!(pack(&rx, profile).is_err(), "{profile}");
        }
    }
}

#[test]
fn menu64_round_trip_and_mirror_at_limit() {
    let rx = ljust(&synthetic(), 65536);
    let slot = pack(&rx, "menu64").unwrap();
    assert_eq!(unpack(&slot, "menu64").unwrap(), rx);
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
        unpack(&damaged, "menu64")
            .unwrap_err()
            .contains("mirror mismatch")
    );
}

#[test]
fn menu64_bounds() {
    let rx = ljust(&synthetic(), MENU_LIMIT + 2);
    let slot = pack(&rx, "menu64").unwrap();
    assert_eq!(unpack(&slot, "menu64").unwrap(), rx);
    assert!(
        unpack(&slot, "menu")
            .unwrap_err()
            .contains("invalid diagnostic size")
    );
    for size in [65535usize, 65538] {
        let bad = ljust(&synthetic(), size);
        assert!(
            pack(&bad, "menu64")
                .unwrap_err()
                .contains("invalid diagnostic size")
        );
    }
}

#[test]
fn flac_profile_ceiling_and_legacy_rejection() {
    let rx = ljust(&synthetic(), MENU96_FLAC_LIMIT);
    let slot = pack(&rx, "menu96-flac").unwrap();
    assert_eq!(unpack(&slot, "menu96-flac").unwrap(), rx);
    assert_eq!(layout(&slot, 1).unwrap().1, 0x1c000);
    let mut too_big = rx.clone();
    too_big.extend_from_slice(&[0, 0]);
    assert!(
        pack(&too_big, "menu96-flac")
            .unwrap_err()
            .contains("invalid diagnostic size")
    );
    assert!(
        unpack(&slot, "menu64")
            .unwrap_err()
            .contains("invalid diagnostic size")
    );
}

#[test]
fn player_profile_ceiling_and_legacy_rejection() {
    let rx = ljust(&synthetic(), 152 * 1024);
    let slot = pack(&rx, "menu152-player").unwrap();
    assert_eq!(unpack(&slot, "menu152-player").unwrap(), rx);
    assert_eq!(layout(&slot, 1).unwrap().1, 0x28000);
    let mut too_big = rx.clone();
    too_big.extend_from_slice(&[0, 0]);
    assert!(
        pack(&too_big, "menu152-player")
            .unwrap_err()
            .contains("invalid diagnostic size")
    );
    assert!(
        unpack(&slot, "menu96-flac")
            .unwrap_err()
            .contains("invalid diagnostic size")
    );
}

#[test]
fn invalid_slot() {
    let slot = pack(&synthetic(), "hello").unwrap();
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
    let slot = pack(&synthetic(), "hello").unwrap();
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
        assert!(pack(&rx, "hello").is_err(), "reset {reset:#x}");
    }
}

#[test]
fn reference_is_pinned() {
    let slot = pack(&synthetic(), "hello").unwrap();
    assert!(reference(&slot).unwrap_err().contains("SHA-256"));
}

#[test]
fn output_boundary() {
    let root = std::env::temp_dir().join(format!("echolab-xtask-emit-{}", std::process::id()));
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
    let root = std::env::temp_dir().join(format!("echolab-xtask-read-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let path = root.join("input");
    fs::write(&path, b"abc").unwrap();
    assert_eq!(echolab_xtask::util::read_bounded(&path, 3).unwrap(), b"abc");
    assert!(
        echolab_xtask::util::read_bounded(&path, 2)
            .unwrap_err()
            .contains("bounded regular file")
    );
    let dir = root.join("dir");
    fs::create_dir(&dir).unwrap();
    assert!(echolab_xtask::util::read_bounded(&dir, 2).is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn optional_real_player_images() {
    let root = echolab_xtask::util::root_dir();
    let live = std::env::var("PLAYER_MEMORY_TEST_ELF")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| root.join("target/live-player-verify/thumbv7m-none-eabi/release/menu"));
    let profile =
        std::env::var("PLAYER_MEMORY_TEST_PROFILE").unwrap_or_else(|_| PLAYER_PROFILE.to_string());
    if live.is_file() {
        let raw = fs::read(&live).unwrap();
        let rx = elf_rx(&raw, &profile).unwrap();
        let slot = pack(&rx, &profile).unwrap();
        assert_eq!(unpack(&slot, &profile).unwrap(), raw_rx(&raw, &profile));
        assert_eq!(verify(&slot, &raw, &profile).unwrap(), rx);
        let mut damaged = slot.clone();
        damaged[CODE + rx.len() - 1] ^= 1;
        assert!(
            verify(&damaged, &raw, &profile)
                .unwrap_err()
                .contains("RX differs")
        );
        for other in ["menu152-player", "menu184-native", "menu192-native"] {
            if other != profile {
                assert!(elf_rx(&raw, other).is_err(), "accepted {other}");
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
    let hardware = root.join("target/hardware-player/thumbv7m-none-eabi/release/menu");
    if hardware.is_file() {
        let raw = fs::read(&hardware).unwrap();
        let rx = elf_rx(&raw, HARDWARE_PLAYER_PROFILE).unwrap();
        let slot = pack(&rx, HARDWARE_PLAYER_PROFILE).unwrap();
        assert_eq!(verify(&slot, &raw, HARDWARE_PLAYER_PROFILE).unwrap(), rx);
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
