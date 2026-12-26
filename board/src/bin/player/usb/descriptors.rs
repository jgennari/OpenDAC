//! Configuration descriptors and endpoint sizing for the optional USB personalities.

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

pub(super) const FULL_SPEED_BULK_MPS: usize = 64;
pub(super) const HIGH_SPEED_BULK_MPS: usize = 512;

const FILE_FS: [u8; 32] = file_configuration(2, FULL_SPEED_BULK_MPS);
const FILE_HS: [u8; 32] = file_configuration(2, HIGH_SPEED_BULK_MPS);
const FILE_OTHER_FS: [u8; 32] = file_configuration(7, FULL_SPEED_BULK_MPS);
const FILE_OTHER_HS: [u8; 32] = file_configuration(7, HIGH_SPEED_BULK_MPS);
pub(super) const FILE_QUALIFIER: [u8; 10] = [10, 6, 0, 2, 0, 0, 0, 64, 1, 0];

const fn file_configuration(kind: u8, mps: usize) -> [u8; 32] {
    let [lo, hi] = (mps as u16).to_le_bytes();
    [
        9, kind, 32, 0, 1, 1, 0, 0x80, 250, 9, 4, 0, 0, 2, 8, 6, 0x50,
        0, // SCSI transparent, bulk-only
        7, 5, 0x81, 2, lo, hi, 0, 7, 5, 0x01, 2, lo, hi, 0,
    ]
}

pub(super) fn file_descriptor(
    kind: u8,
    hs_capable: bool,
    high_speed: bool,
) -> Option<&'static [u8]> {
    match (kind, hs_capable, high_speed) {
        (2, _, false) => Some(&FILE_FS),
        (2, _, true) => Some(&FILE_HS),
        (6, true, _) => Some(&FILE_QUALIFIER),
        (7, true, false) => Some(&FILE_OTHER_HS),
        (7, true, true) => Some(&FILE_OTHER_FS),
        _ => None,
    }
}

pub(super) fn file_high_speed(hs_capable: bool, dsts: u32) -> bool {
    // DSTS.ENUMSPD [2:1]: high speed is 0, both full-speed encodings are nonzero.
    hs_capable && dsts & (3 << 1) == 0
}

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

/// Shared IN space is checked before each EP0 or bulk submission.
pub(super) fn file_hs_ready(hwcfg2: u32, rx: u32, tx: u32) -> bool {
    // Setup overhead, one maximum OUT packet with status, two OUT
    // endpoints (EP0 and EP1), and the global OUT NAK status word.
    const MIN_RX: u32 = 13 + (512 / 4 + 1) + 2 * 2 + 1;
    matches!((hwcfg2 >> 6) & 3, 1 | 3) && rx >= MIN_RX && tx >= 128
}

/// File mode uses two OUT endpoints. 148 RX words cover a 512-byte
/// packet, SETUP/status entries, and global NAK. Both IN layouts reserve
/// 16 words for EP0 and 128 for bulk. Shared cores also reserve 16 words
/// for the unused periodic FIFO.
pub(super) fn file_hs_fifos(hwcfg2: u32, words: u32, dedicated: bool) -> Option<[u32; 3]> {
    let utmi = matches!((hwcfg2 >> 6) & 3, 1 | 3);
    if !utmi || hwcfg2 & (1 << 19) == 0 || words < 308 {
        return None;
    }
    Some(if dedicated {
        [164, (16 << 16) | 164, (128 << 16) | 180]
    } else {
        [148, (144 << 16) | 148, (16 << 16) | 292]
    })
}

/// DWC2 DIEPTSIZ1/DOEPTSIZ1. A zero-length transfer consumes one packet.
pub(super) fn bulk_transfer_size(bytes: usize, mps: usize) -> u32 {
    ((bytes.div_ceil(mps).max(1) as u32) << 19) | bytes as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configurations_walk_to_their_advertised_size() {
        for data in [&DAC[..], &FILE_FS, &FILE_HS, &FILE_OTHER_FS, &FILE_OTHER_HS] {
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
