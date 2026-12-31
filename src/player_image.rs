//! ODP1 emulator container. Fixed Core A RX followed by the bound CAL worker.
//! The release manifest authenticates neither component. Its SHA-256 covers
//! the entire file. The word checksums detect accidental local damage.
use crate::nano_layout::{CATALOG_BASE, CATALOG_BYTES, RX_BASE, RX_BYTES};

pub const MAGIC: &[u8; 4] = b"ODP1";
const HEADER: usize = 16;
const START: usize = HEADER + RX_BYTES as usize;
pub const MAX_BYTES: usize = START + (RX_BASE - CATALOG_BASE - CATALOG_BYTES) as usize;

fn check(bytes: &[u8]) -> u32 {
    bytes.chunks_exact(4).fold(0x811c9dc5u32, |acc, w| {
        (acc ^ u32::from_le_bytes(w.try_into().unwrap())).wrapping_mul(0x01000193)
    })
}

pub fn header(rx: &[u8], cal: &[u8]) -> Result<[u8; HEADER], &'static str> {
    if rx.len() != RX_BYTES as usize
        || !(8..=MAX_BYTES - START).contains(&cal.len())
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
        assert!(header(&rx, &std::vec![0;MAX_BYTES-START+4]).is_err());
    }
}
