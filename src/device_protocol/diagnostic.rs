//! Diagnostic feature reports use the common four-byte device protocol header.
//!
//! Requests use opcode 0x04 for status or 0x05 for loader reset. Status has
//! no payload. Loader reset has the exact ASCII payload `EchoLab Loader`
//! in bytes 4–17. Both requests zero-fill their remaining bytes.
//!
//! Replies use opcode 0x84 or 0x85 respectively. Bytes 4–7 contain uptime in
//! milliseconds, 8–11 the input count, and 12–15 the framebuffer revision,
//! all as little-endian u32 values. Byte 16 contains status flags. Byte 17
//! is 1 if the DAC ID is present and 0 otherwise. Bytes 18–20 contain the
//! three DAC ID bytes when present and are zero otherwise. Bytes 21–63
//! are reserved and must be zero.

use super::{Report, VERSION, has_zero_padding, header, sequence};

const STATUS_REQUEST: u8 = 0x04;
const LOADER_REQUEST: u8 = 0x05;
const STATUS_REPLY: u8 = 0x84;
const LOADER_REPLY: u8 = 0x85;
const LOADER_PAYLOAD: &[u8; 14] = b"EchoLab Loader";
const LOADER_END: usize = 4 + LOADER_PAYLOAD.len();

#[derive(Debug, PartialEq, Eq, Copy, Clone, Default)]
pub struct Diagnostics {
    pub uptime_ms: u32,
    pub inputs: u32,
    pub revision: u32,
    pub flags: u8,
    pub dac_id: Option<[u8; 3]>,
}

pub fn request(seq: u16) -> Report {
    header(STATUS_REQUEST, seq)
}

pub fn loader_request(seq: u16) -> Report {
    let mut report = header(LOADER_REQUEST, seq);
    report[4..LOADER_END].copy_from_slice(LOADER_PAYLOAD);
    report
}

/// Return the reply and whether the caller should schedule a loader reset.
pub fn response(req: &Report, data: Diagnostics) -> Option<(Report, bool)> {
    if req[0] != VERSION {
        return None;
    }
    let (opcode, schedule_loader) = match req[1] {
        STATUS_REQUEST if has_zero_padding(req, 4) => (STATUS_REPLY, false),
        LOADER_REQUEST
            if &req[4..LOADER_END] == LOADER_PAYLOAD && has_zero_padding(req, LOADER_END) =>
        {
            (LOADER_REPLY, true)
        }
        _ => return None,
    };
    let mut report = header(opcode, sequence(req));
    report[4..8].copy_from_slice(&data.uptime_ms.to_le_bytes());
    report[8..12].copy_from_slice(&data.inputs.to_le_bytes());
    report[12..16].copy_from_slice(&data.revision.to_le_bytes());
    report[16] = data.flags;
    if let Some(dac_id) = data.dac_id {
        report[17] = 1;
        report[18..21].copy_from_slice(&dac_id);
    }
    Some((report, schedule_loader))
}

pub fn decode(report: &Report, seq: u16) -> Option<Diagnostics> {
    if report[0] != VERSION
        || !matches!(report[1], STATUS_REPLY | LOADER_REPLY)
        || sequence(report) != seq
        || !has_zero_padding(report, 21)
    {
        return None;
    }
    let dac_id = match report[17] {
        0 if report[18..21] == [0; 3] => None,
        1 => Some(report[18..21].try_into().ok()?),
        _ => return None,
    };
    Some(Diagnostics {
        uptime_ms: u32::from_le_bytes(report[4..8].try_into().ok()?),
        inputs: u32::from_le_bytes(report[8..12].try_into().ok()?),
        revision: u32::from_le_bytes(report[12..16].try_into().ok()?),
        flags: report[16],
        dac_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_and_loader_use_the_same_payload() {
        let seq = 0xabcd;
        let data = Diagnostics {
            uptime_ms: 0x04030201,
            inputs: 0x08070605,
            revision: 0x0c0b0a09,
            flags: 0x0d,
            dac_id: Some([0x43, 0x00, 0x31]),
        };
        let (status, schedule_loader) = response(&request(seq), data).unwrap();
        assert!(!schedule_loader);
        assert_eq!(
            &status[..21],
            &[
                1, 0x84, 0xcd, 0xab, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 1, 0x43, 0, 0x31
            ]
        );
        let (loader, schedule_loader) = response(&loader_request(seq), data).unwrap();
        assert!(schedule_loader);
        assert_eq!(loader[1], 0x85);
        assert_eq!(loader[2..], status[2..]);
        assert_eq!(decode(&status, seq), Some(data));
        assert_eq!(decode(&loader, seq), Some(data));
    }

    #[test]
    fn requests_require_exact_format() {
        let seq = 7;
        for offset in (0..2).chain(4..64) {
            let mut report = loader_request(seq);
            report[offset] ^= 0x80;
            assert_eq!(response(&report, Diagnostics::default()), None);
        }
        let mut report = request(seq);
        report[4] = 1;
        assert_eq!(response(&report, Diagnostics::default()), None);
        let report = super::super::request(seq, super::super::Command::Status);
        assert_eq!(response(&report, Diagnostics::default()), None);
    }

    #[test]
    fn decode_rejects_wrong_header_and_noncanonical_payload() {
        let seq = 11;
        let data = Diagnostics::default();
        let (report, _) = response(&request(seq), data).unwrap();
        assert_eq!(decode(&report, seq), Some(data));
        assert_eq!(decode(&report, seq + 1), None);
        for (offset, byte) in [(0, 2), (1, 0x81), (17, 2), (18, 1), (21, 1), (63, 1)] {
            let mut malformed = report;
            malformed[offset] = byte;
            assert_eq!(decode(&malformed, seq), None);
        }
    }
}
