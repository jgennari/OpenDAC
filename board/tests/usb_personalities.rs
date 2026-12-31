// Exercise the same parser, descriptors and PCM queue the firmware uses.
#![cfg(feature = "player")]

#[allow(dead_code)]
#[path = "../src/bin/player/usb/audio.rs"]
mod audio;
#[allow(dead_code)]
#[path = "../src/bin/player/usb/bot.rs"]
mod bot;
#[path = "../src/bin/player/usb/control.rs"]
mod control;
#[path = "../src/bin/player/usb/descriptors.rs"]
mod descriptors;
#[path = "../src/bin/player/usb/tx.rs"]
mod tx;

#[test]
fn file_configuration_and_other_speed_match_the_negotiated_link() {
    for (status, mps, other_mps) in [(0, 512u16, 64u16), (2, 64, 512), (6, 64, 512)] {
        let hs = descriptors::file_high_speed(true, status);
        for (kind, packet_size) in [(2, mps), (7, other_mps)] {
            let descriptor = descriptors::file_descriptor(kind, true, hs).unwrap();
            let [lo, hi] = packet_size.to_le_bytes();
            assert_eq!(&descriptor[..9], &[9, kind, 32, 0, 1, 1, 0, 0x80, 250]);
            assert_eq!(&descriptor[18..25], &[7, 5, 0x81, 2, lo, hi, 0]);
            assert_eq!(&descriptor[25..32], &[7, 5, 0x01, 2, lo, hi, 0]);
        }
        assert_eq!(
            descriptors::file_descriptor(6, true, hs),
            Some(&[10, 6, 0, 2, 0, 0, 0, 64, 1, 0][..])
        );
    }

    assert!(!descriptors::file_high_speed(false, 0));
    let full_speed = descriptors::file_descriptor(2, false, false).unwrap();
    assert_eq!(&full_speed[22..24], &[64, 0]);
    for kind in [6, 7] {
        assert_eq!(descriptors::file_descriptor(kind, false, false), None);
    }
}

#[test]
fn high_speed_file_fifos_require_utmi_dynamic_sizing_and_fit_in_308_words() {
    let dynamic = 1 << 19;
    let utmi = 1 << 6;
    for dedicated in [false, true] {
        assert_eq!(descriptors::file_hs_fifos(utmi, 308, dedicated), None);
        assert_eq!(descriptors::file_hs_fifos(dynamic, 308, dedicated), None);
        assert_eq!(
            descriptors::file_hs_fifos(dynamic | (2 << 6), 308, dedicated),
            None
        );
        assert_eq!(
            descriptors::file_hs_fifos(dynamic | utmi, 307, dedicated),
            None
        );

        let [rx, nonperiodic, ep1] =
            descriptors::file_hs_fifos(dynamic | utmi, 308, dedicated).unwrap();
        assert_eq!(
            descriptors::file_hs_fifos(dynamic | (3 << 6), 308, dedicated),
            Some([rx, nonperiodic, ep1])
        );
        let nonperiodic_words = nonperiodic >> 16;
        let ep1_words = ep1 >> 16;
        assert_eq!(rx, nonperiodic & 0xffff);
        assert_eq!(rx + nonperiodic_words, ep1 & 0xffff);
        assert_eq!(rx + nonperiodic_words + ep1_words, 308);
        assert!(rx > 13 + (512 / 4 + 1) + 2 * 2);
        assert!(nonperiodic_words >= if dedicated { 16 } else { 16 + 128 });
        assert!(ep1_words >= if dedicated { 128 } else { 16 });
    }
}

#[test]
fn file_transfer_sizes_cover_cbw_sector_and_short_in_packets() {
    for (mps, sizes) in [
        (64, [(0, 1), (13, 1), (64, 1), (65, 2), (511, 8), (512, 8)]),
        (512, [(0, 1), (13, 1), (64, 1), (65, 1), (511, 1), (512, 1)]),
    ] {
        assert_eq!(
            descriptors::bulk_transfer_size(mps, mps),
            (1 << 19) | mps as u32
        );
        for (bytes, packets) in sizes {
            assert_eq!(
                descriptors::bulk_transfer_size(bytes, mps),
                (packets << 19) | bytes as u32
            );
        }
    }
}

#[test]
fn fixed_fifo_file_requires_a_whole_packet_in_both_directions() {
    let utmi = 1 << 6;
    assert!(descriptors::file_hs_ready(utmi, 148, 128));
    assert!(descriptors::file_hs_ready(utmi | (1 << 19), 164, 128));
    // HW 1.0.0, read through the USB1 report on c2eae53.
    assert!(descriptors::file_hs_ready(0x0820_cc42, 147, 128));
    assert!(!descriptors::file_hs_ready(utmi, 146, 128));
    assert!(!descriptors::file_hs_ready(utmi, 147, 127));
    assert!(!descriptors::file_hs_ready(0, 164, 144));
}
