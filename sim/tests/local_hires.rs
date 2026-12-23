//! Optional full-track replay. Recordings and decoded samples stay local.
use opendac::ui::Event;
use opendac_sim::nano::Nano;

#[test]
#[ignore = "requires NANO_TRACK pointing to a stereo 24-bit 96 kHz FLAC, flac and a linked player"]
fn full_rate_track() {
    let path = std::path::PathBuf::from(std::env::var_os("NANO_TRACK").unwrap());
    let data = std::fs::read(&path).unwrap();
    assert_eq!(&data[..4], b"fLaC");
    let info = u64::from_be_bytes(data[18..26].try_into().unwrap());
    assert_eq!(info >> 44, 96000);
    assert_eq!((info >> 41) & 7, 1);
    assert_eq!((info >> 36) & 31, 23);
    let frames = (info & ((1 << 36) - 1)) as usize;
    let mut nano =
        Nano::load(&std::fs::read(opendac_xtask::player::test_image()).unwrap()).unwrap();
    nano.mount(vec![(
        path.file_name().unwrap().to_str().unwrap().into(),
        data,
    )])
    .unwrap();
    nano.run(16_000_000).unwrap();
    nano.device_enumerate().unwrap();
    for _ in 0..2 {
        nano.input(Event::Select);
        nano.run(5_000_000).unwrap();
    }
    nano.drain_wire();
    nano.input(Event::Play);
    let mut wire = Vec::new();
    let mut idle = 0;
    for tick in 0..frames.div_ceil(4000) + 240 {
        nano.run(1_000_000).unwrap();
        let chunk = nano.drain_wire();
        if chunk.is_empty() && !wire.is_empty() {
            idle += 1;
            if idle >= 10 {
                break;
            }
        } else {
            idle = 0;
        }
        wire.extend(chunk);
        if tick % 720 == 0 {
            eprintln!("{} frames captured", wire.len() / 2);
        }
    }
    let status = nano.device_ntv1(2).unwrap();
    eprintln!("NTV1 {status:?}");
    assert_eq!(&status[..5], &[4, 96000, frames as u32, frames as u32, 0]);
    assert_eq!((status[6], status[9], status[12]), (0, 0, 0));
    let decode = std::process::Command::new("flac")
        .args([
            "-d",
            "-c",
            "--force-raw-format",
            "--endian=little",
            "--sign=signed",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(decode.status.success());
    assert_eq!(decode.stdout.len(), frames * 6);
    let samples = decode
        .stdout
        .chunks_exact(3)
        .map(|s| u32::from_le_bytes([0, s[0], s[1], s[2]]));
    let start =
        wire.iter().position(|&v| v != 0).unwrap() - samples.clone().position(|v| v != 0).unwrap();
    assert!(start.is_multiple_of(2));
    for (i, v) in samples.enumerate() {
        assert_eq!(wire[start + i], v, "wire slot {i}");
    }
    assert!(wire[start + frames * 2..].iter().all(|&v| v == 0));
}
