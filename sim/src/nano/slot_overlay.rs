//! Exercise the resident Thumb kernel against a disposable SDMMC1 card.
use super::*;

#[test]
#[ignore = "run scripts/slot-overlay.sh to build paired fixtures"]
fn load_swap_and_reject() {
    let dir = std::path::PathBuf::from(std::env::var_os("OVERLAY_DIR").unwrap());
    let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
    let base = std::fs::read(std::env::var_os("OVERLAY_BASE").unwrap()).unwrap();
    validate_release_slot(&base).unwrap();
    let kernel = read("kernel.bin");
    let a = read("record-a");
    let b = read("record-b");
    let tone = read("record-tone");
    assert!(tone.len() > 512);
    let mut samples = [0i16; 48];
    opendac::Tone::new(1000).unwrap().render(&mut samples);
    let digest = samples
        .into_iter()
        .fold((-5i32) as u32, |v, s| v.rotate_left(5) ^ s as u32);
    for (damage, expected) in [
        (None, [42, 3, 12, digest, 3]),
        (Some(0), [2, 0, 0, 0, 0]),
        (Some(1024 * 1024 + 4), [4, 0, 0, 0, 0]),
        (Some(1024 * 1024 + 9 * 512 + 24), [6, 3, 0, 0, 0]),
        (Some(1024 * 1024 + 19 * 512), [6, 3, 12, 0, 0]),
    ] {
        let mut image = base[..1024 * 1024 + 27 * 512].to_vec();
        for (i, data) in [&a, &b, &tone].into_iter().enumerate() {
            let start = 1024 * 1024 + i * 9 * 512;
            image[start..start + data.len()].copy_from_slice(data);
        }
        if let Some(offset) = damage {
            image[offset] ^= 1;
        }
        let mut nano = Nano::load(&kernel).unwrap();
        nano.enable_stack_measurement();
        nano.attach_emmc(EmmcImage::retail(&image));
        let mailbox = |n: &mut Nano| {
            std::array::from_fn::<_, 5, _>(|i| n.board.read(0x03004000 + i as u32 * 4, 4).unwrap())
        };
        for _ in 0..500 {
            nano.run(10_000).unwrap();
            if mailbox(&mut nano)[0] != 0 {
                break;
            }
        }
        let got = mailbox(&mut nano);
        eprintln!(
            "damage {damage:?}, mailbox {got:?}, pc {:#x}",
            nano.cpu.pc()
        );
        let peak = nano.stack_watermarks().unwrap().msp_peak_bytes;
        eprintln!("MSP peak {peak} bytes");
        assert!((1..=3840).contains(&peak));
        assert_eq!(got, expected);
        for addr in (0x03022000..0x03023000).step_by(4) {
            assert_eq!(nano.board.read(addr, 4).unwrap(), 0);
        }
    }
}

// Keep normal controller semantics. In particular do not grant retail large
// transfers or change how interrupts are delivered for this proof.
fn primary_card(slot: &[u8], sd: bool) -> EmmcImage {
    assert_eq!(slot.len(), opendac::nano_layout::SLOT_BYTES);
    let mut card = if sd {
        EmmcImage::formatted_internal_sd()
    } else {
        EmmcImage::formatted()
    };
    for (i, chunk) in slot.chunks_exact(512).enumerate() {
        card.store(8192 + i as u32, chunk.try_into().unwrap());
    }
    card
}

#[test]
#[ignore = "requires paired slot expectations built by scripts/slot-overlay.sh"]
fn probe_unmodified_primary() {
    let dir = std::path::PathBuf::from(std::env::var_os("OVERLAY_DIR").unwrap());
    let base = std::fs::read(std::env::var_os("OVERLAY_BASE").unwrap()).unwrap();
    validate_release_slot(&base).unwrap();
    let probe = std::fs::read(dir.join("probe.bin")).unwrap();
    let run = |card: EmmcImage, expected: [u32; 4]| {
        let mut nano = Nano::load(&probe).unwrap();
        nano.enable_stack_measurement();
        nano.attach_emmc(card);
        let mut polls = 0;
        while polls < 500 && nano.board.read(0x03004000, 4).unwrap() == 0 {
            nano.run(10_000).unwrap();
            polls += 1;
        }
        let result =
            std::array::from_fn(|i| nano.board.read(0x03004000 + i as u32 * 4, 4).unwrap());
        let peak = nano.stack_watermarks().unwrap().msp_peak_bytes;
        eprintln!("primary probe {result:?}, MSP {peak}, {polls} instruction batches");
        assert_eq!(result, expected);
        assert!((1..=3840).contains(&peak));
        nano.take_emmc().unwrap()
    };
    for sd in [false, true] {
        let card = run(primary_card(&base, sd), [42, 0, 18, 0]);
        for (i, sector) in base.chunks_exact(512).enumerate() {
            assert_eq!(&card.read_sector(8192 + i as u32).unwrap()[..], sector);
        }
    }
    run(EmmcImage::formatted_internal_sd(), [2, 0, 0, 2]);
    // Independent offsets for the standard two-module slot.
    for (i, lba) in [1, 2, 449, 450, 641, 642, 672, 22527]
        .into_iter()
        .enumerate()
    {
        let mut card = primary_card(&base, true);
        let mut damaged = card.read_sector(8192 + lba).unwrap();
        damaged[511] ^= 1;
        card.store(8192 + lba, damaged);
        run(card, [4, lba, i as u32 + 1, 4]);
    }
    for card in [
        primary_card(&base, true).with_data_crc_error(17, 8192 + 450, 64),
        primary_card(&base, true).with_data_timeout(17, 8192 + 450, 64),
    ] {
        // Interrupt faults persist during release. Preserve the original
        // transfer failure and require quarantine on the host side.
        run(card, [7, 450, 4, 3]);
    }
    // Short completion rejects the sector but lets the driver retire.
    run(
        primary_card(&base, true).with_short_transfer(17, 8192 + 450, 64),
        [3, 450, 4, 3],
    );
}
