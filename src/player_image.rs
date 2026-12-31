//! ODP1 emulator container. Fixed Core A RX followed by the companion module.
//! The release manifest authenticates neither component. Its SHA-256 covers
//! the entire file. The word checksums detect accidental local damage.
use crate::nano_layout::{COMPANION_BYTES, RX_BYTES};

pub const MAGIC: &[u8; 4] = b"ODP1";
const HEADER: usize = 16;
const START: usize = HEADER + RX_BYTES as usize;
const LEGACY_CAL_MAX: usize = 48 * 1024;
pub const MAX_BYTES: usize = START + COMPANION_BYTES as usize;

fn check(bytes: &[u8]) -> u32 {
    bytes.chunks_exact(4).fold(0x811c9dc5u32, |acc, w| {
        (acc ^ u32::from_le_bytes(w.try_into().unwrap())).wrapping_mul(0x01000193)
    })
}

pub fn header(rx: &[u8], cal: &[u8]) -> Result<[u8; HEADER], &'static str> {
    if rx.len() != RX_BYTES as usize
        || !((8..=LEGACY_CAL_MAX).contains(&cal.len()) || cal.len() == COMPANION_BYTES as usize)
        || !cal.len().is_multiple_of(4)
    {
        return Err("Incorrect player size");
    }
    let mut out = [0; HEADER];
    out[..4].copy_from_slice(MAGIC);
    out[4..8].copy_from_slice(&(cal.len() as u32).to_le_bytes());
    out[8..12].copy_from_slice(&check(rx).to_le_bytes());
    out[12..].copy_from_slice(&check(cal).to_le_bytes());
    Ok(out)
}

pub fn decode(data: &[u8]) -> Result<(&[u8], &[u8]), &'static str> {
    let rx = data.get(HEADER..START).ok_or("Incorrect player size")?;
    let cal = &data[START..];
    let expected = header(rx, cal)?;
    if data[..HEADER] != expected {
        return Err("invalid split player header or checksum");
    }
    Ok((rx, cal))
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    #[test]
    fn complete_pair_required() {
        let rx = std::vec![0xab;RX_BYTES as usize];
        let cal = [3; 16];
        let mut file = [header(&rx, &cal).unwrap().as_slice(), &rx, &cal].concat();
        assert_eq!(decode(&file), Ok((rx.as_slice(), cal.as_slice())));
        for i in [0, 4, 8, 12, HEADER, START - 1, START, START + 15] {
            file[i] ^= 1;
            assert!(decode(&file).is_err());
            file[i] ^= 1;
        }
        for n in [0, HEADER, START, START + 4, START + 12, START + 15] {
            assert!(decode(&file[..n]).is_err());
        }
        for size in [LEGACY_CAL_MAX, COMPANION_BYTES as usize] {
            let companion = std::vec![0x32; size];
            let file = [header(&rx, &companion).unwrap().as_slice(), &rx, &companion].concat();
            assert_eq!(decode(&file).unwrap().1, companion);
        }
        for size in [
            LEGACY_CAL_MAX + 4,
            COMPANION_BYTES as usize - 4,
            MAX_BYTES - START + 4,
        ] {
            assert!(header(&rx, &std::vec![0; size]).is_err());
        }
    }
}
