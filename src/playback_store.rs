//! Build-paired playback renderer directory. All words are little endian.
//! Only the build creates entries. CRC detects damage, not provenance.
use crate::signal_store::{self, crc32};

pub const OFFSET: usize = signal_store::OFFSET + signal_store::BYTES;
pub const EXTENT: usize = 32 * 1024;
pub const BYTES: usize = 2 * EXTENT;
// Slot extents are spaced 32 KiB apart. ABI 1 requires both images to
// fit the data cache while leaving a separate 12 KiB execution prefix.
pub const CACHE: usize = 10 * 1024;
pub const RUN: usize = EXTENT - CACHE * 2;
const _: () = assert!(RUN >= CACHE && CACHE.is_multiple_of(512));
pub const BASE: u32 = 0x0304_0000;
pub const MAGIC: &[u8; 8] = b"ODPLY130";
pub const HEADER: usize = 32;
const ROW: usize = HEADER + 4;
pub const DIRECTORY: usize = MAGIC.len() + 2 * ROW;
pub const ENTRY: u32 = 33;
const _: () = assert!(OFFSET + BYTES <= crate::nano_layout::SLOT_BYTES);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Screen {
    Settings = 1,
    Eq = 2,
}

impl Screen {
    pub const ALL: [Self; 2] = [Self::Settings, Self::Eq];

    pub const fn offset(self) -> usize {
        (self as usize - 1) * EXTENT
    }

    fn row(self) -> usize {
        MAGIC.len() + (self as usize - 1) * ROW
    }

    fn check(self, header: &[u8]) -> Result<usize, &'static str> {
        let len = word(header, 12) as usize;
        if &header[..4] != b"PLY1"
            || word(header, 4) != 1
            || word(header, 8) != self as u32
            || !(HEADER + 2..=CACHE).contains(&len)
            || !len.is_multiple_of(2)
            || word(header, 16) != ENTRY
            || word(header, 20) as usize != OFFSET + self.offset()
            || word(header, 24) != BASE
            || word(header, 28) != 0
        {
            return Err("invalid playback descriptor");
        }
        Ok(len)
    }

    /// Only use with the resident, linked directory. Never trust slot lengths.
    pub fn length(self, directory: &[u8; DIRECTORY]) -> usize {
        word(directory, self.row() + 12) as usize
    }

    pub fn checksum(self, directory: &[u8; DIRECTORY]) -> u32 {
        word(directory, self.row() + HEADER)
    }

    pub fn matches(
        self,
        directory: &[u8; DIRECTORY],
        image: &[u8],
        mut service: impl FnMut(),
    ) -> bool {
        let row = self.row();
        image.len() == self.length(directory)
            && (HEADER + 2..=CACHE).contains(&image.len())
            && image[..HEADER] == directory[row..row + HEADER]
            && image.chunks(256).fold(0, |crc, chunk| {
                service();
                signal_store::extend_crc32(crc, chunk)
            }) == self.checksum(directory)
    }
}

fn word(bytes: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap())
}

/// Reconstruct the sole canonical directory from a complete store, including
/// padding checks. Fixed ordering rules out duplicate IDs and aliased extents.
pub fn directory(store: &[u8]) -> Result<[u8; DIRECTORY], &'static str> {
    if store.len() != BYTES {
        return Err("wrong playback store size");
    }
    let mut result = [0; DIRECTORY];
    result[..8].copy_from_slice(MAGIC);
    for screen in Screen::ALL {
        let extent = &store[screen.offset()..][..EXTENT];
        let len = screen.check(extent)?;
        if extent[len..].iter().any(|&byte| byte != 0) {
            return Err("nonzero playback padding");
        }
        let row = &mut result[screen.row()..][..ROW];
        row[..HEADER].copy_from_slice(&extent[..HEADER]);
        row[HEADER..].copy_from_slice(&crc32(&extent[..len]).to_le_bytes());
    }
    Ok(result)
}

pub fn validate(rx: &[u8], store: &[u8]) -> Result<bool, &'static str> {
    let mut positions = rx.windows(8).enumerate().filter(|(_, v)| *v == MAGIC);
    let Some((start, _)) = positions.next() else {
        return if store.len() == BYTES && store.iter().all(|&b| b == 0) {
            Ok(false)
        } else {
            Err("unpaired playback store")
        };
    };
    if positions.next().is_some() || !rx[start..].starts_with(&directory(store)?) {
        return Err("ambiguous or stale playback directory");
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_pair_and_legacy() {
        let mut store = [0; BYTES];
        assert_eq!(validate(&[], &store), Ok(false));
        for screen in Screen::ALL {
            let part = &mut store[screen.offset()..][..EXTENT];
            for (chunk, value) in part.chunks_exact_mut(4).zip([
                u32::from_le_bytes(*b"PLY1"),
                1,
                screen as u32,
                34,
                ENTRY,
                (OFFSET + screen.offset()) as u32,
                BASE,
                0,
            ]) {
                chunk.copy_from_slice(&value.to_le_bytes());
            }
            part[32..34].copy_from_slice(&0x4770u16.to_le_bytes());
        }
        let rx = directory(&store).unwrap();
        assert_eq!(validate(&rx, &store), Ok(true));
        assert!(validate(&rx, &store[1..]).is_err());
        assert!(validate(&[], &store).is_err());
        for i in 0..DIRECTORY {
            assert!(validate(&rx[..i], &store).is_err());
        }
        let mut duplicate = [0; DIRECTORY * 2];
        duplicate[..DIRECTORY].copy_from_slice(&rx);
        duplicate[DIRECTORY..].copy_from_slice(&rx);
        assert!(validate(&duplicate, &store).is_err());
        for screen in Screen::ALL {
            let start = screen.offset();
            assert!(screen.matches(&rx, &store[start..start + 34], || {}));
            for i in (0..35).chain([EXTENT - 1]) {
                store[start + i] ^= 1;
                assert!(validate(&rx, &store).is_err());
                if i < 34 {
                    assert!(!screen.matches(&rx, &store[start..start + 34], || {}));
                }
                store[start + i] ^= 1;
            }
        }
    }
}
