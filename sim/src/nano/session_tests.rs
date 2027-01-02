use super::*;
use opendac::{
    device_protocol::{Command, Reply, diagnostic, framebuffer},
    nano_layout::{
        CODEC_BASE, CRASH_BASE, CRASH_SESSION_OFFSET, SCRATCH_BYTES, STACK_TOP, USB_BYTES,
    },
    ui::{Directory, Event, Framebuffer, MusicList, MusicRow, Ui},
};
const CRU_BASE: u32 = 0x4018_0000;

fn owner(nano: &mut Nano) -> u32 {
    nano.board
        .read(CRASH_BASE + CRASH_SESSION_OFFSET, 4)
        .unwrap()
}

fn control_input(nano: &mut Nano, seq: &mut u16, event: Event) {
    assert_eq!(
        nano.device_command(*seq, Command::Input(event)).unwrap(),
        Reply::Ack
    );
    *seq += 1;
    nano.run(4_000_000).unwrap();
}

fn sd_retired(nano: &mut Nano) {
    assert_ne!(nano.board.read(CRU_BASE + 0xc4, 4).unwrap() & 2, 0);
    assert_ne!(nano.board.read(CRU_BASE + 0x84, 4).unwrap() & 0x100, 0);
}

fn words(nano: &mut Nano, start: u32, bytes: u32) -> Vec<u32> {
    (start..start + bytes)
        .step_by(4)
        .map(|address| nano.board.read(address, 4).unwrap())
        .collect()
}

fn mount(nano: &mut Nano, name: &str, flac: &[u8]) {
    nano.mount(vec![(name.into(), flac.to_vec())]).unwrap();
}

fn open_album(nano: &mut Nano, seq: &mut u16) {
    // Open Files, then enter the folder so the root listing is cached.
    control_input(nano, seq, Event::Select);
    control_input(nano, seq, Event::Select);
}

const HOME_PLAYER_TO_USB: i32 = 2;

fn select_usb_file_from_home(nano: &mut Nano, seq: &mut u16) {
    for event in [
        Event::Rotate(HOME_PLAYER_TO_USB),
        Event::Select,
        Event::Rotate(2),
        Event::Select,
    ] {
        control_input(nano, seq, event);
    }
}

fn expect_track(nano: &mut Nano, parent: &str, title: &str) {
    let mut ui = Ui::nano();
    ui.set_battery(opendac::battery::Battery {
        level: Some(3), // Virtual Nano boots with 800 counts.
        ..Default::default()
    });
    ui.enable_music();
    ui.input(Event::Select);
    ui.set_music_directory(
        Directory::Loaded {
            folders: 0,
            tracks: 1,
        },
        true,
        0,
        1,
    );
    let mut expected = Framebuffer::default();
    ui.render_music_list_serviced(
        &mut expected,
        [title, "", "", ""],
        MusicList {
            parent,
            position: 1,
            total: 1,
            kinds: [MusicRow::Track; 3],
            active: None,
        },
        &mut || {},
    );
    for _ in 0..40 {
        if framebuffer(nano.frame()) == expected {
            return;
        }
        nano.run(250_000).unwrap();
    }
    panic!("missing {parent}/{title} listing");
}

fn play_first_track(nano: &mut Nano, seq: &mut u16, rate: u32) {
    assert_eq!(nano.device_ntc1(*seq, Some(2)).unwrap(), (2, 0));
    *seq += 1;
    control_input(nano, seq, Event::Play);
    for _ in 0..120 {
        let probe = nano.playback_probe();
        if nano.codec_unmuted() && probe.tx && probe.dma_channels == 1 << 5 {
            let status = nano.device_ntv1(*seq).unwrap();
            *seq += 1;
            assert_eq!(status[1], rate);
            assert!(
                !probe.cal_idle,
                "compressed playback did not acquire Core B"
            );
            assert!(nano.drain_wire().iter().any(|&sample| sample != 0));
            return;
        }
        nano.run(250_000).unwrap();
    }
    panic!("no active {rate} Hz playback: {:?}", nano.playback_probe());
}

fn audio_retired(nano: &mut Nano) {
    let probe = nano.playback_probe();
    assert!(!probe.tx && probe.dma_channels == 0, "{probe:?}");
    assert!(probe.cal_idle && probe.irq_closed, "{probe:?}");
    assert!(!nano.codec_unmuted());
}

fn music_usb_file_usb_dac_music_handoff(nano: &mut Nano, internal_sd: bool, probe: u8) {
    mount(
        nano,
        "ALBUM/FIRST.flac",
        include_bytes!("testdata/replay-96000-24.flac"),
    );
    for address in (STACK_TOP..STACK_TOP + SCRATCH_BYTES).step_by(4) {
        nano.board.write(address, 4, !address).unwrap();
    }
    nano.device_enumerate().unwrap();
    assert_eq!(owner(nano), 1);
    assert!(
        words(nano, STACK_TOP, SCRATCH_BYTES)
            .iter()
            .all(|&word| word == 0),
        "startup proof did not clear scratch before the player took ownership"
    );
    let mut request = [0; 64];
    request[..4].copy_from_slice(&[1, 0x1e, 0xaa, 0xbb]);
    let report = nano.device_exchange(&request).unwrap();
    assert_eq!(&report[..8], b"\x01\x9e\xaa\xbbUSB1");
    assert_eq!(&report[12..16], &(308u32 << 16).to_le_bytes());
    assert_eq!(report[32] & 3, 1);
    check_reserved(nano, "Control before Music");
    let mut seq = 1;
    control_input(nano, &mut seq, Event::Select);
    assert_eq!(owner(nano), 2);
    assert_eq!(nano.board.sd.card_width(), 4);
    open_album(nano, &mut seq);
    expect_track(nano, "ALBUM", "FIRST.flac");
    play_first_track(nano, &mut seq, 96_000);
    assert_eq!(nano.board.sd.card_width(), 4);
    check_reserved(nano, "first playback");
    control_input(nano, &mut seq, Event::Back);
    for _ in 0..100 {
        let probe = nano.playback_probe();
        if !probe.tx && probe.cal_idle {
            break;
        }
        nano.run(250_000).unwrap();
    }
    audio_retired(nano);
    control_input(nano, &mut seq, Event::Back);
    control_input(nano, &mut seq, Event::Back);
    control_input(nano, &mut seq, Event::Back);
    let native_overlay = words(nano, CODEC_BASE, USB_BYTES);
    let mut image = if internal_sd {
        EmmcImage::formatted_internal_sd()
    } else {
        EmmcImage::formatted()
    };
    if probe != 0 {
        for n in 0..9 {
            image.store(
                471104 + 16384 + n,
                core::array::from_fn(|i| i as u8 ^ n as u8),
            );
        }
        let mut request = [0; 64];
        request[..8].copy_from_slice(b"\x01\x20\x43\x10IRD1");
        request[8] = probe;
        let reply = nano.device_exchange(&request).unwrap();
        assert_eq!(reply[1], 0xa0);
        assert_eq!(&reply[4..9], &request[4..9]);
    }
    nano.attach_emmc(image);
    nano.file_utmi();
    // Enter USB File from the Player selection on Home.
    select_usb_file_from_home(nano, &mut seq);
    nano.run(18_000_000).unwrap();
    assert_eq!(owner(nano), 4);
    assert_eq!(nano.board.read(CRU_BASE + 0xc4, 4).unwrap() & 2, 0);
    audio_retired(nano);
    let file_overlay = words(nano, CODEC_BASE, USB_BYTES);
    assert_ne!(native_overlay, file_overlay);
    assert!(file_overlay.iter().all(|&word| word == 0));
    assert_eq!(nano.board.sd.card_width(), 4);
    nano.replay_file_transfers(probe);
    check_reserved(nano, "USB File");
    // The last acknowledged eject must return to Control without wheel input.
    nano.run(60_000_000).unwrap();
    nano.device_enumerate().unwrap();
    assert_eq!(owner(nano), 1);
    sd_retired(nano);
    assert_eq!(nano.board.sd.card_width(), 1);
    mount(
        nano,
        "NEW/SECOND.flac",
        include_bytes!("testdata/audible88.flac"),
    );
    check_reserved(nano, "return from USB File");
    let mut request = [0; 64];
    request[..4].copy_from_slice(&[1, 0x1f, 0x55, 0xaa]);
    let reply = nano.device_exchange(&request).unwrap();
    assert_eq!(&reply[..8], b"\x01\x9f\x55\xaaIO01");
    let counts: Vec<_> = reply[8..56]
        .chunks_exact(12)
        .map(|row| {
            (
                u32::from_le_bytes(row[..4].try_into().unwrap()),
                u32::from_le_bytes(row[4..8].try_into().unwrap()),
            )
        })
        .collect();
    // Two 32+1 reads and the first bank of the interrupted read.
    let cap = match (internal_sd, probe) {
        (true, 0) => 8,
        (false, 0) => 1,
        (_, cap) => cap,
    };
    let reads = 2 * 9u32.div_ceil(u32::from(cap));
    let writes = if probe == 0 { 18 } else { 0 };
    assert_eq!(counts, [(5, 98), (0, 0), (reads, 18), (writes, writes)]);
    assert_eq!(reply[58], 4);
    assert_eq!(reply[56], if internal_sd { 24 } else { 12 });
    let resets = u32::from_le_bytes(reply[60..64].try_into().unwrap());
    assert!(resets >= 2);
    for page in [1, 2] {
        request[4] = page;
        let reply = nano.device_exchange(&request).unwrap();
        assert_eq!(&reply[4..8], b"IO01");
        assert_eq!(reply[57], page);
        assert_eq!(
            u32::from_le_bytes(reply[60..64].try_into().unwrap()),
            resets
        );
        if page == 1 || probe == 0 {
            assert_ne!(u32::from_le_bytes(reply[8..12].try_into().unwrap()), 0);
            assert_ne!(u32::from_le_bytes(reply[12..16].try_into().unwrap()), 0);
        }
        if page == 2 {
            assert_eq!(reply[40], 0, "unexpected internal driver failure");
        }
    }
    nano.take_emmc().unwrap();

    for event in [Event::Rotate(-1), Event::Select] {
        control_input(nano, &mut seq, event);
    }
    nano.run(18_000_000).unwrap();
    assert_eq!(owner(nano), 3);
    sd_retired(nano);
    audio_retired(nano);
    let dac_overlay = words(nano, CODEC_BASE, USB_BYTES);
    assert_ne!(
        file_overlay, dac_overlay,
        "USB DAC did not initialize its queue"
    );
    check_reserved(nano, "USB DAC");
    nano.input(Event::Back);
    nano.run(18_000_000).unwrap();
    nano.device_enumerate().unwrap();
    assert_eq!(owner(nano), 1);
    audio_retired(nano);
    check_reserved(nano, "return from USB DAC");
    for event in [
        Event::Back,
        Event::Rotate(-HOME_PLAYER_TO_USB),
        Event::Select,
    ] {
        control_input(nano, &mut seq, event);
    }
    assert_eq!(owner(nano), 2);
    open_album(nano, &mut seq);
    expect_track(nano, "NEW", "SECOND.flac");
    play_first_track(nano, &mut seq, 88_200);
    assert_ne!(words(nano, CODEC_BASE, USB_BYTES), dac_overlay);
    check_reserved(nano, "playback after USB and card replacement");
}

fn reserved_words(nano: &Nano) -> impl Iterator<Item = u32> + use<> {
    use super::image::{
        COMPANION_BASE, COMPANION_END, HIGH_CATALOG_BASE, LEGACY_CATALOG_BASE,
        LEGACY_RETENTION_BASE,
    };
    use opendac::nano_layout::{
        CAL_RX_BASE, CATALOG_BYTES, CODEC_BASE, CODEC_END, CRASH_BASE, FOREGROUND_START,
        HIGHRAM1_END, PAGE, RX_BASE,
    };
    let size = nano.board.cal_module_size() as u32;
    let (handoff, delivery_end, cal_tail, catalog_tail) = if nano.board.has_extension() {
        (
            COMPANION_BASE,
            COMPANION_END,
            CAL_RX_BASE + size..HIGH_CATALOG_BASE,
            HIGH_CATALOG_BASE + CATALOG_BYTES..HIGHRAM1_END,
        )
    } else {
        (
            LEGACY_CATALOG_BASE,
            LEGACY_RETENTION_BASE + size,
            0..0,
            0..0,
        )
    };
    let gap_end = if nano.foreground_used.is_some() {
        FOREGROUND_START
    } else {
        RX_BASE
    };
    (CRASH_BASE + PAGE..CODEC_BASE)
        .step_by(4)
        .chain((CODEC_END..handoff).step_by(4))
        .chain((delivery_end..gap_end).step_by(4))
        .chain(cal_tail.step_by(4))
        .chain(catalog_tail.step_by(4))
}

pub(super) fn seed_reserved(nano: &mut Nano) {
    for address in reserved_words(nano) {
        nano.board.write(address, 4, !address).unwrap();
    }
    poison_foreground(nano);
}

pub(super) fn poison_foreground(nano: &mut Nano) {
    use opendac::nano_layout::{FOREGROUND_END, FOREGROUND_START};
    if nano.foreground_used.is_some() {
        for address in (FOREGROUND_START..FOREGROUND_END).step_by(4) {
            nano.board.write(address, 4, !address).unwrap();
        }
    }
}

// Only the sectors actually staged at boot replace canaries. Check their
// bytes too, including the zero padding in the final partial sector.
fn reserved_value(nano: &Nano, address: u32) -> u32 {
    nano.signal_backing
        .as_ref()
        .and_then(|store| store.staged_word(address))
        .unwrap_or(!address)
}

pub(super) fn check_reserved(nano: &mut Nano, stage: &str) {
    use opendac::nano_layout::{FOREGROUND_END, FOREGROUND_START};
    let unused = nano.foreground_used.map_or(FOREGROUND_END, |used| {
        FOREGROUND_START + used.next_multiple_of(4)
    });
    for address in reserved_words(nano).chain((unused..FOREGROUND_END).step_by(4)) {
        assert_eq!(
            nano.board.read(address, 4).unwrap(),
            reserved_value(nano, address),
            "reserved RAM changed at {address:#010x} during {stage}"
        );
    }
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_tools_overlay() {
    const START: u32 = 0x0301_8000;
    const END: u32 = 0x0301_c000;

    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&data).unwrap();
    nano.enable_stack_measurement();
    nano.device_enumerate().unwrap();
    nano.run(16_000_000).unwrap();
    let mut seq = 1;
    for event in [Event::Rotate(1), Event::Select, Event::Select] {
        control_input(&mut nano, &mut seq, event);
    }

    let card = nano.take_emmc().unwrap();
    let expected: Vec<u8> = (0..32)
        .flat_map(|i| card.read_sector(8192 + 4096 + i).unwrap())
        .collect();
    assert_eq!(&expected[..4], b"SIG1");
    nano.attach_emmc_raw(card);
    let window = |nano: &mut Nano| -> Vec<u8> {
        (START..END)
            .step_by(4)
            .flat_map(|a| nano.board.read(a, 4).unwrap().to_le_bytes())
            .collect()
    };
    for pass in 0..2 {
        nano.drain_wire();
        control_input(&mut nano, &mut seq, Event::Play);
        assert!(
            (0..120).any(|_| {
                nano.run(250_000).unwrap();
                nano.drain_wire().iter().any(|&word| word != 0) && nano.codec_unmuted()
            }),
            "Tools did not play on pass {pass}, owner {} {:?}",
            owner(&mut nano),
            nano.playback_probe()
        );
        assert_eq!(owner(&mut nano), 5);
        assert!(nano.board.cal_reset_asserted());
        assert!(window(&mut nano) == expected);
        control_input(&mut nano, &mut seq, Event::Back);
        nano.run(16_000_000).unwrap();
        audio_retired(&mut nano);
        assert_eq!(owner(&mut nano), 1);
        assert!(window(&mut nano).iter().all(|&b| b == 0));
    }
    let mut card = nano.take_emmc().unwrap();
    let mut sector = card.read_sector(8192 + 4097).unwrap();
    sector[14] ^= 1;
    card.store(8192 + 4097, sector);
    nano.attach_emmc_raw(card);
    nano.drain_wire();
    control_input(&mut nano, &mut seq, Event::Play);
    nano.run(16_000_000).unwrap();
    assert_eq!(owner(&mut nano), 1);
    assert!(!nano.codec_unmuted());
    assert!(nano.drain_wire().iter().all(|&v| v == 0));
    assert!(window(&mut nano).iter().all(|&b| b == 0));

    // Verified retirement allows a clean retry after restoring the media.
    let mut card = nano.take_emmc().unwrap();
    sector[14] ^= 1;
    card.store(8192 + 4097, sector);
    nano.attach_emmc_raw(card);
    control_input(&mut nano, &mut seq, Event::Play);
    nano.run(16_000_000).unwrap();
    assert_eq!(owner(&mut nano), 5);
    assert!(nano.codec_unmuted());
    assert!(window(&mut nano) == expected);
    control_input(&mut nano, &mut seq, Event::Back);
    nano.run(16_000_000).unwrap();
    audio_retired(&mut nano);
    assert!(window(&mut nano).iter().all(|&b| b == 0));

    let peaks = nano.stack_watermarks().unwrap();
    println!("Tools restart: {peaks:?}");
    use opendac_xtask::metrics::{MIN_STACK_FREE_BYTES, MSP_BYTES, PSP_BYTES};
    assert!((1..=MSP_BYTES - MIN_STACK_FREE_BYTES).contains(&peaks.msp_peak_bytes));
    assert!((1..=PSP_BYTES - MIN_STACK_FREE_BYTES).contains(&peaks.psp_peak_bytes));
    assert!(nano.playback_probe().stack_floors_intact);
}

#[test]
#[ignore = "requires a linked player ELF"]
fn linked_music_preserves_sysram0_candidate() {
    use opendac::nano_layout::PAGE;

    let window = super::dual_tests::PLAYBACK_CANDIDATE;
    let addresses = (window.start - PAGE..window.end + PAGE).step_by(4);
    let check = |nano: &mut Nano, stage: &str, slice: usize| {
        for address in addresses.clone() {
            assert_eq!(
                nano.board.read(address, 4).unwrap(),
                reserved_value(nano, address),
                "SYSRAM0 canary changed at {address:#010x} during {stage}, slice {slice}"
            );
        }
    };

    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&data).unwrap();
    assert!(nano.board.has_extension(), "requires split player layout");
    for address in addresses.clone() {
        nano.board.write(address, 4, !address).unwrap();
    }
    mount(
        &mut nano,
        "ALBUM/TRACK.flac",
        include_bytes!("testdata/restart-96000-24.flac"),
    );
    nano.device_enumerate().unwrap();
    let mut seq = 1;
    control_input(&mut nano, &mut seq, Event::Select);
    open_album(&mut nano, &mut seq);
    expect_track(&mut nano, "ALBUM", "TRACK.flac");
    check(&mut nano, "before playback", 0);

    for stage in ["first playback", "restarted playback"] {
        nano.drain_wire();
        play_first_track(&mut nano, &mut seq, 96_000);
        check(&mut nano, stage, 0);
        let dma_arms = nano.playback_probe().dma_arms;
        // Drain each slice separately so samples from startup cannot satisfy it.
        for slice in 1..=12 {
            nano.run(250_000).unwrap();
            check(&mut nano, stage, slice);
            let probe = nano.playback_probe();
            assert!(
                probe.tx && !probe.cal_idle && nano.codec_unmuted(),
                "music inactive during {stage}, slice {slice}: {probe:?}"
            );
            assert!(
                nano.drain_wire().iter().any(|&sample| sample != 0),
                "no nonzero PCM during {stage}, slice {slice}"
            );
        }
        assert!(
            nano.playback_probe().dma_arms > dma_arms,
            "no DMA refills during {stage}"
        );

        control_input(&mut nano, &mut seq, Event::Back);
        for slice in 0..100 {
            check(&mut nano, "stopping", slice);
            let probe = nano.playback_probe();
            if !probe.tx && probe.cal_idle {
                break;
            }
            nano.run(250_000).unwrap();
        }
        audio_retired(&mut nano);
        nano.run(250_000).unwrap();
        audio_retired(&mut nano);
        check(&mut nano, "stopped", 0);
    }
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_music_usb_file_usb_dac_music_handoff() {
    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    for dedicated in [true, false] {
        let mut nano = Nano::load(&data).unwrap();
        *nano.board.usb() = usb::Controller::new(dedicated);
        seed_reserved(&mut nano);
        nano.enable_stack_measurement();
        music_usb_file_usb_dac_music_handoff(&mut nano, false, 0);
        let peaks = nano.stack_watermarks().unwrap();
        println!("dedicated USB buffers {dedicated}: {peaks:?}");
        use opendac_xtask::metrics::{MIN_STACK_FREE_BYTES, MSP_BYTES, PSP_BYTES};
        assert!((1..=MSP_BYTES - MIN_STACK_FREE_BYTES).contains(&peaks.msp_peak_bytes));
        assert!((1..=PSP_BYTES - MIN_STACK_FREE_BYTES).contains(&peaks.psp_peak_bytes));
        assert!(nano.playback_probe().stack_floors_intact);
    }
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_music_usb_file_internal_sd() {
    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&data).unwrap();
    *nano.board.usb() = usb::Controller::new(true);
    seed_reserved(&mut nano);
    music_usb_file_usb_dac_music_handoff(&mut nano, true, 0);
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_music_usb_file_internal_write_failure_preserves_removable_io() {
    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&data).unwrap();
    *nano.board.usb() = usb::Controller::new(true);
    mount(
        &mut nano,
        "ALBUM/TRACK.flac",
        include_bytes!("testdata/replay-96000-24.flac"),
    );
    let first_sector = 471_104 + 16_384;
    let image = EmmcImage::formatted_internal_sd().with_data_crc_error(24, first_sector + 1, 64);
    nano.attach_emmc(image);
    nano.device_enumerate().unwrap();
    nano.file_utmi();
    let mut seq = 1;
    select_usb_file_from_home(&mut nano, &mut seq);
    nano.run(18_000_000).unwrap();
    assert_eq!(owner(&mut nano), 4);
    nano.replay_file_internal_write_failure();
    let image = nano.take_emmc().unwrap();
    assert_eq!(image.read_sector(first_sector), Some([0x41; 512]));
    for offset in 2..9 {
        assert_eq!(image.read_sector(first_sector + offset), Some([0; 512]));
    }
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_failed_retirement_keeps_the_music_overlay() {
    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&data).unwrap();
    mount(
        &mut nano,
        "ALBUM/TRACK.flac",
        include_bytes!("testdata/replay-96000-24.flac"),
    );
    nano.device_enumerate().unwrap();
    let mut seq = 1;
    control_input(&mut nano, &mut seq, Event::Select);
    open_album(&mut nano, &mut seq);
    play_first_track(&mut nano, &mut seq, 96_000);
    nano.inject_stuck_dma();
    for _ in 0..100 {
        nano.run(250_000).unwrap();
        let status = nano.device_ntv1(seq).unwrap();
        seq += 1;
        if status[0] == 6 {
            break;
        }
    }
    assert_eq!(nano.device_ntv1(seq).unwrap()[0], 6);
    seq += 1;
    let overlay = words(&mut nano, CODEC_BASE, USB_BYTES);
    for event in [
        Event::Back,
        Event::Back,
        Event::Back,
        Event::Back,
        Event::Rotate(2),
        Event::Select,
        Event::Rotate(2),
        Event::Select,
    ] {
        control_input(&mut nano, &mut seq, event);
    }
    assert_eq!(
        nano.device_exchange(&diagnostic::loader_request(seq))
            .unwrap()[1],
        0xe5,
        "Loader accepted the quarantined session"
    );
    assert_eq!(owner(&mut nano), 2);
    let probe = nano.playback_probe();
    assert_eq!(probe.dma_channels, 1 << 5);
    assert!(probe.irq_closed && !nano.codec_unmuted(), "{probe:?}");
    assert_eq!(words(&mut nano, CODEC_BASE, USB_BYTES), overlay);
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_music_usb_file_internal_probes() {
    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    for probe in [1, 2, 4, 8] {
        let mut nano = Nano::load(&data).unwrap();
        *nano.board.usb() = usb::Controller::new(true);
        seed_reserved(&mut nano);
        music_usb_file_usb_dac_music_handoff(&mut nano, true, probe);
    }
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_music_usb_file_physical_sd_loss_after_internal_eject() {
    replay_linked_file_sd_loss(false);
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_music_usb_file_late_sd_detect_after_internal_eject() {
    replay_linked_file_sd_loss(true);
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_music_usb_file_sd_loss_back_after_unplug() {
    let mut nano = open_linked_file_loss_session();
    nano.file_sd_read_fault(true);
    nano.set_power_inputs(false, false);
    nano.input(Event::Back);
    nano.run(20_000_000).unwrap();
    assert_eq!(owner(&mut nano), 4, "unplug without confirmed SD loss");

    nano.set_power_inputs(true, false);
    nano.board.sd.signal_removal();
    nano.input(Event::Back);
    nano.run(20_000_000).unwrap();
    assert_eq!(owner(&mut nano), 4, "connected internal LUN still offered");

    nano.set_power_inputs(false, false);
    // The model keeps GOTGCTL B-session valid even as GRF loses USB present.
    nano.run(4_000_000).unwrap();
    assert_eq!(owner(&mut nano), 4, "unplug alone must wait for Back");
    nano.input(Event::Back);
    verify_linked_file_loss_exit(&mut nano);
}

fn replay_linked_file_sd_loss(late_detect: bool) {
    let mut nano = open_linked_file_loss_session();
    nano.replay_file_sd_loss(late_detect);
    verify_linked_file_loss_exit(&mut nano);
}

fn open_linked_file_loss_session() -> Nano {
    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&data).unwrap();
    *nano.board.usb() = usb::Controller::new(true);
    nano.set_power_inputs(true, false);
    seed_reserved(&mut nano);
    mount(
        &mut nano,
        "ALBUM/TRACK.flac",
        include_bytes!("testdata/replay-96000-24.flac"),
    );
    let mut image = EmmcImage::formatted_internal_sd();
    for offset in 0..9 {
        image.store(471_104 + 16_384 + offset, [0x52; 512]);
    }
    nano.attach_emmc(image);
    nano.device_enumerate().unwrap();
    let mut request = [0; 64];
    request[..8].copy_from_slice(b"\x01\x20\x43\x10IRD1");
    request[8] = 0x80;
    let reply = nano.device_exchange(&request).unwrap();
    assert_eq!(reply[1], 0xa0);
    assert_eq!(&reply[4..9], &request[4..9]);
    nano.file_utmi();
    let mut seq = 1;
    select_usb_file_from_home(&mut nano, &mut seq);
    nano.run(18_000_000).unwrap();
    assert_eq!(owner(&mut nano), 4);
    audio_retired(&mut nano);
    nano
}

fn verify_linked_file_loss_exit(nano: &mut Nano) {
    // Sample retirement at the handoff. The Control-side EQ rescan can
    // deassert the shared SD reset while opening Internal storage.
    for _ in 0..20_000 {
        if owner(nano) == 1 {
            break;
        }
        nano.run(1_000).unwrap();
    }
    assert_eq!(owner(nano), 1);
    sd_retired(nano);
    nano.device_enumerate().unwrap();
    assert_eq!(owner(nano), 1);
    audio_retired(nano);
    check_reserved(nano, "return after SD loss");
}

#[path = "internal_screen_tests.rs"]
mod internal_screen_tests;
