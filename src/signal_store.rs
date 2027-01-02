//! Canonical, build-paired Signal Tools store outside the boot payloads.
pub const OFFSET: usize = 2 * 1024 * 1024;
pub const BYTES: usize = 32768;
pub const EXTENT: usize = BYTES / 2;
pub const MAGIC: &[u8; 8] = b"ODSIG120";

pub fn crc32(bytes: &[u8]) -> u32 {
    extend_crc32(0, bytes)
}

/// Continue a finalized CRC across a bounded chunk. Start with zero.
pub fn extend_crc32(previous: u32, bytes: &[u8]) -> u32 {
    // One nibble at a time keeps the table to 64 bytes on the Nano.
    const TABLE: [u32; 16] = {
        let mut table = [0; 16];
        let mut index = 0;
        while index < 16 {
            let mut value = index as u32;
            let mut bit = 0;
            while bit < 4 {
                value = (value >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(value & 1));
                bit += 1;
            }
            table[index] = value;
            index += 1;
        }
        table
    };
    let mut crc = !previous;
    for &b in bytes {
        crc ^= u32::from(b);
        crc = (crc >> 4) ^ TABLE[(crc & 15) as usize];
        crc = (crc >> 4) ^ TABLE[(crc & 15) as usize];
    }
    !crc
}

pub fn validate(rx: &[u8], store: &[u8]) -> Result<bool, &'static str> {
    if store.len() != BYTES {
        return Err("wrong signal store size");
    }
    let mut positions = rx.windows(8).enumerate().filter(|(_, v)| *v == MAGIC);
    let Some((start, _)) = positions.next() else {
        return if store.iter().all(|&b| b == 0) {
            Ok(false)
        } else {
            Err("unpaired signal store")
        };
    };
    if positions.next().is_some() {
        return Err("ambiguous signal catalog");
    }
    let catalog = rx
        .get(start + 8..start + 24)
        .ok_or("truncated signal catalog")?;
    for (i, part) in store.chunks_exact(EXTENT).enumerate() {
        let word = |b: &[u8], p| u32::from_le_bytes(b[p..p + 4].try_into().unwrap());
        let len = word(catalog, i * 8) as usize;
        let bad = |p| {
            let v = word(part, p) as usize;
            v & 1 == 0 || v < 33 || v >= len
        };
        if !(34..=EXTENT).contains(&len)
            || !len.is_multiple_of(2)
            || &part[..4] != b"SIG1"
            || word(part, 4) != 1
            || word(part, 8) != i as u32 + 1
            || word(part, 12) as usize != len
            || bad(16)
            || bad(20)
            || word(part, 16) == word(part, 20)
            || word(part, 24) != 144
            || word(part, 28) != 8
            || crc32(&part[..len]) != word(catalog, i * 8 + 4)
            || part[len..].iter().any(|&b| b != 0)
        {
            return Err("invalid signal module");
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chunked_crc_matches_standard_vector() {
        let bytes = b"123456789";
        for split in 0..=bytes.len() {
            assert_eq!(
                extend_crc32(crc32(&bytes[..split]), &bytes[split..]),
                0xcbf43926
            );
        }
    }

    #[test]
    fn pairing() {
        let mut store = [0; BYTES];
        assert_eq!(validate(&[], &store), Ok(false));
        let mut rx = [0; 24];
        rx[..8].copy_from_slice(MAGIC);
        for (i, p) in store.chunks_exact_mut(EXTENT).enumerate() {
            p[..4].copy_from_slice(b"SIG1");
            for (j, v) in [1, i as u32 + 1, 36, 33, 35, 144, 8]
                .into_iter()
                .enumerate()
            {
                p[4 + j * 4..8 + j * 4].copy_from_slice(&v.to_le_bytes());
            }
            rx[8 + i * 8] = 36;
            rx[12 + i * 8..16 + i * 8].copy_from_slice(&crc32(&p[..36]).to_le_bytes());
        }
        assert_eq!(validate(&rx, &store), Ok(true));
        assert!(validate(&rx[..23], &store).is_err());
        assert!(validate(&[], &store).is_err());
        for index in [0, 4, 8, 12, 16, 20, 24, 28, 32, 36, EXTENT + 35, BYTES - 1] {
            store[index] ^= 1;
            assert!(validate(&rx, &store).is_err());
            store[index] ^= 1;
        }
    }
}
