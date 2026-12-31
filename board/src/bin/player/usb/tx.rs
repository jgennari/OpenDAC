//! Word packing and FIFO credit checks shared by EP0 and bulk IN.

pub(super) fn has_space(available: u32, dedicated: bool, bytes: usize) -> bool {
    (available & 0xffff) >= bytes.div_ceil(4) as u32 && (dedicated || available & 0xff0000 != 0)
}

pub(super) fn write_words(data: &[u8], mut write_word: impl FnMut(u32)) {
    let (words, tail) = data.as_chunks::<4>();
    for word in words {
        write_word(u32::from_le_bytes(*word));
    }
    if !tail.is_empty() {
        let mut word = 0;
        for &byte in tail.iter().rev() {
            word = (word << 8) | u32::from(byte);
        }
        write_word(word);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_little_endian_words_and_pads_only_a_partial_tail() {
        let data: [u8; 512] = core::array::from_fn(|i| (i % 251 + 1) as u8);
        // Include status ZLP, control replies, BOT status and both bulk MPS.
        for len in [0, 1, 2, 3, 4, 5, 13, 63, 64, 65, 511, 512] {
            let mut bytes = Vec::new();
            write_words(&data[..len], |word| bytes.extend(word.to_le_bytes()));
            assert_eq!(bytes.len(), len.div_ceil(4) * 4);
            assert_eq!(bytes[..len], data[..len]);
            assert!(bytes[len..].iter().all(|&byte| byte == 0));
        }
    }

    #[test]
    fn requires_word_capacity_and_a_queue_slot_for_shared_fifos() {
        let slot = 1 << 16;
        for (bytes, words) in [
            (0, 0),
            (1, 1),
            (4, 1),
            (5, 2),
            (13, 4),
            (64, 16),
            (512, 128),
        ] {
            assert!(has_space(words, true, bytes));
            assert!(!has_space(words, false, bytes));
            assert!(has_space(slot | words, false, bytes));
            if words != 0 {
                assert!(!has_space(slot | (words - 1), false, bytes));
                assert!(!has_space(words - 1, true, bytes));
            }
        }
    }
}
