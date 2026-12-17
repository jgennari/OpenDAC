//! Feature reports for the muted 1 kHz proof run. Start requests a three-second
//! run (144,000 frames), and Stop lets the host end it early.
//!
//! Requests use opcode 0x06 and carry a command in byte 4: Status (0), Start
//! (1), or Stop (2). Start requires the exact ASCII token `EchoLab Muted`
//! in bytes 5–17. Status and Stop have no additional payload.
//!
//! Replies use opcode 0x86 and echo the request sequence. Byte 4 is the state
//! (0 idle, 1 queued, 2 running, 3 stopping, 4 complete, 5 failed). Byte 5 is
//! the error, bytes 6–9 hold the little-endian frame count, and bytes 10–13
//! hold four flag bytes. All trailing bytes in either report must be zero.

use super::{Report, VERSION, has_zero_padding, header, sequence};

const REQUEST: u8 = 0x06;
const REPLY: u8 = 0x86;
const STATUS: u8 = 0;
const START: u8 = 1;
const STOP: u8 = 2;
const START_TOKEN: &[u8] = b"EchoLab Muted";
const START_END: usize = 5 + START_TOKEN.len();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Status,
    Start,
    Stop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub state: u8,
    pub error: u8,
    pub frames: u32,
    pub flags: [u8; 4],
}

pub fn request(seq: u16, cmd: Command) -> Report {
    let mut report = header(REQUEST, seq);
    report[4] = match cmd {
        Command::Status => STATUS,
        Command::Start => {
            report[5..START_END].copy_from_slice(START_TOKEN);
            START
        }
        Command::Stop => STOP,
    };
    report
}

pub fn parse(req: &Report) -> Option<Command> {
    if req[0] != VERSION || req[1] != REQUEST {
        return None;
    }
    match req[4] {
        STATUS if has_zero_padding(req, 5) => Some(Command::Status),
        START if &req[5..START_END] == START_TOKEN && has_zero_padding(req, START_END) => {
            Some(Command::Start)
        }
        STOP if has_zero_padding(req, 5) => Some(Command::Stop),
        _ => None,
    }
}

/// Encode a status reply to a request already accepted by [`parse`].
pub fn response(req: &Report, status: Status) -> Report {
    let mut report = header(REPLY, sequence(req));
    report[4] = status.state;
    report[5] = status.error;
    report[6..10].copy_from_slice(&status.frames.to_le_bytes());
    report[10..14].copy_from_slice(&status.flags);
    report
}

pub fn decode(report: &Report, seq: u16) -> Option<Status> {
    if report[0] != VERSION
        || report[1] != REPLY
        || sequence(report) != seq
        || report[4] > 5
        || !has_zero_padding(report, 14)
    {
        return None;
    }
    Some(Status {
        state: report[4],
        error: report[5],
        frames: u32::from_le_bytes(report[6..10].try_into().ok()?),
        flags: report[10..14].try_into().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_match_wire_format() {
        for (cmd, bytes) in [
            (Command::Status, &b"\x01\x06\xcd\xab\x00"[..]),
            (Command::Start, &b"\x01\x06\xcd\xab\x01EchoLab Muted"[..]),
            (Command::Stop, &b"\x01\x06\xcd\xab\x02"[..]),
        ] {
            let report = request(0xabcd, cmd);
            let mut expected = [0; super::super::REPORT_LEN];
            expected[..bytes.len()].copy_from_slice(bytes);
            assert_eq!(report, expected);
            assert_eq!(parse(&report), Some(cmd));
        }
    }

    #[test]
    fn parse_rejects_bad_headers_commands_tokens_and_padding() {
        for cmd in [Command::Status, Command::Start, Command::Stop] {
            let report = request(7, cmd);
            for offset in (0..2).chain(5..report.len()) {
                let mut malformed = report;
                malformed[offset] ^= 0x80;
                assert_eq!(parse(&malformed), None, "{cmd:?} byte {offset}");
            }
        }
        let mut report = request(7, Command::Status);
        report[4] = 3;
        assert_eq!(parse(&report), None);
        report[4] = 1;
        assert_eq!(parse(&report), None);
    }

    #[test]
    fn replies_match_wire_format_and_round_trip_all_states() {
        let seq = 0xabcd;
        let req = request(seq, Command::Start);
        for state in 0..=5 {
            let status = Status {
                state,
                error: 0x84,
                frames: 144_000,
                flags: [0x10, 0x20, 0x30, 0x40],
            };
            let report = response(&req, status);
            let mut expected = [0; super::super::REPORT_LEN];
            expected[..14].copy_from_slice(&[
                1, 0x86, 0xcd, 0xab, state, 0x84, 0x80, 0x32, 0x02, 0, 0x10, 0x20, 0x30, 0x40,
            ]);
            assert_eq!(report, expected);
            assert_eq!(decode(&report, seq), Some(status));
        }
    }

    #[test]
    fn decode_rejects_bad_headers_states_and_padding() {
        let seq = 7;
        let report = response(&request(seq, Command::Status), Status::default());
        assert_eq!(decode(&report, seq + 1), None);
        for offset in (0..2).chain(14..report.len()) {
            let mut malformed = report;
            malformed[offset] ^= 0x80;
            assert_eq!(decode(&malformed, seq), None, "byte {offset}");
        }
        let mut malformed = report;
        malformed[4] = 6;
        assert_eq!(decode(&malformed, seq), None);
    }
}
