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
        let mut image = base.clone();
        for (i, data) in [&a, &b, &tone].into_iter().enumerate() {
            let start = 1024 * 1024 + i * 9 * 512;
            image[start..start + data.len()].copy_from_slice(data);
        }
        if let Some(offset) = damage {
            image[offset] ^= 1;
        }
        let mut nano = Nano::load(&kernel).unwrap();
        nano.enable_stack_measurement();
        nano.attach_emmc(primary_card(&image, true));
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

#[test]
#[ignore = "requires paired Signal Tools images built by scripts/slot-overlay.sh"]
fn signal_swaps_from_primary() {
    use opendac::signal::{Live, Signal};
    let dir = std::path::PathBuf::from(std::env::var_os("OVERLAY_DIR").unwrap());
    let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
    let kernel = read("signals.bin");
    let mut base = std::fs::read(std::env::var_os("OVERLAY_BASE").unwrap()).unwrap();
    validate_release_slot(&base).unwrap();
    let a = read("sustained");
    let b = read("finite");
    let second = 1024 * 1024 + 16384;
    base[1024 * 1024..1024 * 1024 + a.len()].copy_from_slice(&a);
    base[second..second + b.len()].copy_from_slice(&b);

    let run = |card, expected: [u32; 5], completed: usize| {
        let mut nano = Nano::load(&kernel).unwrap();
        nano.enable_stack_measurement();
        nano.attach_emmc(card);
        for _ in 0..2000 {
            nano.run(10_000).unwrap();
            if nano.board.read(0x03004000, 4).unwrap() != 0 {
                break;
            }
        }
        let got = std::array::from_fn(|i| nano.board.read(0x03004000 + i as u32 * 4, 4).unwrap());
        let peak = nano.stack_watermarks().unwrap().msp_peak_bytes;
        eprintln!("signal storage {got:?}, MSP {peak}");
        assert_eq!(got, expected);
        assert!((1..=3840).contains(&peak));
        let mut services = 0;
        for (n, signal) in [Signal::Sine(440), Signal::Linear, Signal::Sine(440)]
            .into_iter()
            .enumerate()
        {
            let mut block = [[0; 2]; 480];
            if n < completed {
                assert_eq!(
                    Live::new(signal).unwrap().render_serviced(
                        signal,
                        false,
                        false,
                        &mut block,
                        &mut || services += 1
                    ),
                    (480, false)
                );
            }
            for (i, sample) in block.into_iter().flatten().enumerate() {
                assert_eq!(
                    nano.board
                        .read(0x03010000 + 4 * (960 * n + i) as u32, 4)
                        .unwrap(),
                    sample,
                    "block {n} sample {i}"
                );
            }
        }
        assert_eq!(nano.board.read(0x03004020, 4).unwrap(), services);
        for addr in (0x03018000..0x0301c000)
            .chain(0x03020000..0x03020200)
            .step_by(4)
        {
            assert_eq!(nano.board.read(addr, 4).unwrap(), 0);
        }
    };
    for sd in [true, false] {
        run(primary_card(&base, sd), [42, 480, 480, 480, 0], 3);
    }
    let lba = 8192 + (second / 512) as u32 + 1;
    for card in [
        primary_card(&base, true).with_data_crc_error(17, lba, 64),
        primary_card(&base, true).with_data_timeout(17, lba, 64),
    ] {
        run(card, [7, 480, 0, 0, 3], 1);
    }
    run(
        primary_card(&base, true).with_short_transfer(17, lba, 64),
        [3, 480, 0, 0, 3],
        1,
    );
    base[second + b.len() - 1] ^= 1;
    run(primary_card(&base, true), [6, 480, 0, 0, 6], 1);
    base[second..second + b.len()].fill(0);
    run(primary_card(&base, true), [6, 480, 0, 0, 6], 1);
}
