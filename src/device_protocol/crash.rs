//! Warm-start crash breadcrumb over USB Control.
use super::{Report, VERSION, has_zero_padding, header, sequence};

pub const READ: u8 = 0x1a;
pub const CLEAR: u8 = 0x1b;
pub const WORDS: usize = 15;
pub const FORMAT: u32 = 1 << 24;
pub const PANIC: u32 = 1 << 9;
pub const FRAME_VALID: u32 = 1 << 10;
pub const FRAME_PSP: u32 = 1 << 11;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Read,
    Clear,
}

pub fn request(seq: u16, operation: Operation) -> Report {
    header(
        match operation {
            Operation::Read => READ,
            Operation::Clear => CLEAR,
        },
        seq,
    )
}

pub fn operation(report: &Report) -> Option<Operation> {
    if report[0] != VERSION || !has_zero_padding(report, 4) {
        return None;
    }
    match report[1] {
        READ => Some(Operation::Read),
        CLEAR => Some(Operation::Clear),
        _ => None,
    }
}

pub fn response(request: &Report, words: Option<&[u32; WORDS]>) -> Report {
    let mut reply = header(request[1] | 0x80, sequence(request));
    if let Some(words) = words {
        for (word, bytes) in words.iter().zip(reply[4..].chunks_exact_mut(4)) {
            bytes.copy_from_slice(&word.to_le_bytes());
        }
    }
    reply
}

/// A matching empty reply has all-zero data. A clear acknowledgment has the same shape.
pub fn decode(report: &Report, seq: u16, operation: Operation) -> Option<Option<[u32; WORDS]>> {
    let expected = request(seq, operation);
    if report[0] != expected[0] || report[1] != (expected[1] | 0x80) || sequence(report) != seq {
        return None;
    }
    if has_zero_padding(report, 4) {
        return Some(None);
    }
    if operation != Operation::Read || u32::from(report[7]) << 24 != FORMAT {
        return None;
    }
    let mut words = [0; WORDS];
    for (word, bytes) in words.iter_mut().zip(report[4..].chunks_exact(4)) {
        *word = u32::from_le_bytes(bytes.try_into().ok()?);
    }
    Some(Some(words))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_reports_match_sequence_shape_and_operation() {
        let read = request(9, Operation::Read);
        let clear = request(9, Operation::Clear);
        let mut invalid = clear;
        invalid[63] = 1;
        assert_eq!(operation(&invalid), None);
        assert_eq!(operation(&read), Some(Operation::Read));
        assert_eq!(operation(&clear), Some(Operation::Clear));
        let mut words = [0xface_dead; WORDS];
        words[0] = FORMAT | PANIC;
        assert_eq!(
            decode(&response(&read, Some(&words)), 9, Operation::Read),
            Some(Some(words))
        );
        assert_eq!(
            decode(&response(&read, None), 9, Operation::Read),
            Some(None)
        );
        assert_eq!(
            decode(&response(&clear, None), 9, Operation::Clear),
            Some(None)
        );
        assert_eq!(
            decode(&response(&clear, Some(&words)), 9, Operation::Clear),
            None
        );
        assert_eq!(
            decode(&response(&read, Some(&words)), 10, Operation::Read),
            None
        );
        assert_eq!(
            decode(&response(&read, Some(&words)), 9, Operation::Clear),
            None
        );
    }
}
