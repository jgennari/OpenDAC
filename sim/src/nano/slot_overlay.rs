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
