//! Full-speed configuration descriptors for the optional USB personalities.

pub(super) const DAC: [u8; 100] = [
    9, 2, 100, 0, 2, 1, 0, 0x80, 250, 9, 4, 0, 0, 0, 1, 1, 0, 0, // AudioControl
    9, 0x24, 1, 0, 1, 30, 0, 1, 1, // UAC 1.0, streaming interface 1
    12, 0x24, 2, 1, 1, 1, 0, 2, 3, 0, 0, 0, // USB streaming terminal
    9, 0x24, 3, 2, 2, 3, 0, 1, 0, // Speaker terminal
    9, 4, 1, 0, 0, 1, 2, 0, 0, // Zero bandwidth
    9, 4, 1, 1, 1, 1, 2, 0, 0, // Stereo playback
    7, 0x24, 1, 1, 1, 1, 0, // Terminal 1, PCM
    11, 0x24, 2, 1, 2, 2, 16, 1, 0x80, 0xbb, 0, // Type I, 48 kHz
    9, 5, 0x02, 0x09, 196, 0, 1, 0, 0, // Adaptive isochronous OUT
    7, 0x25, 1, 0, 2, 0, 0, // Fixed rate, no endpoint controls
];

pub(super) const FILE: [u8; 32] = [
    9, 2, 32, 0, 1, 1, 0, 0x80, 250, 9, 4, 0, 0, 2, 8, 6, 0x50,
    0, // SCSI transparent, bulk-only
    7, 5, 0x81, 2, 64, 0, 0, 7, 5, 0x01, 2, 64, 0, 0,
];

/// Dynamic DWC2 layout in words. Shared cores route both bulk and EP0
/// through the nonperiodic queue. Leave space for EP0 beside a full sector.
pub(super) fn file_fifos(dedicated: bool) -> [u32; 3] {
    if dedicated {
        [96, (32 << 16) | 96, (128 << 16) | 128]
    } else {
        [96, (144 << 16) | 96, (16 << 16) | 240]
    }
}

#[test]
fn file_fifo_layout_has_sector_space_and_no_overlap() {
    for dedicated in [false, true] {
        let [rx, shared, ep1] = file_fifos(dedicated);
        assert_eq!(rx, shared & 0xffff);
        assert_eq!(rx + (shared >> 16), ep1 & 0xffff);
        assert_eq!((ep1 & 0xffff) + (ep1 >> 16), 256);
        assert!(shared >> 16 >= 16);
        assert!(if dedicated {
            ep1 >> 16 >= 128
        } else {
            shared >> 16 >= 144
        });
    }
}

/// DWC2 DIEPTSIZ1. A terminating zero-length packet still consumes one packet.
pub(super) fn bulk_transfer_size(bytes: usize) -> u32 {
    ((bytes.div_ceil(64).max(1) as u32) << 19) | bytes as u32
}

#[test]
fn bulk_in_sector_and_short_transfers() {
    for (bytes, packets) in [(0, 1), (13, 1), (64, 1), (65, 2), (511, 8), (512, 8)] {
        assert_eq!(bulk_transfer_size(bytes), (packets << 19) | bytes as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configurations_walk_to_their_advertised_size() {
        for data in [&DAC[..], &FILE[..]] {
            assert_eq!(
                data.len(),
                usize::from(u16::from_le_bytes([data[2], data[3]]))
            );
            let mut remainder = data;
            while let Some(&size) = remainder.first() {
                assert!(size >= 2);
                remainder = &remainder[usize::from(size)..];
            }
        }
        assert_eq!(
            &DAC[DAC.len() - 16..DAC.len() - 7],
            &[9, 5, 2, 9, 196, 0, 1, 0, 0]
        );
    }
}
