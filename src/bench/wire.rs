//! One 64-byte Live feature report uploads and starts a bench plan.
//! Requests (0x0b) and replies (0x8b) share the Live version and sequence
//! header followed by `BENCH` at bytes 4–8. All integers are little-endian.
//! Byte 9 is the command or reply state. Run requests hold the case count at
//! byte 10, the gap at bytes 12–13, and eight-byte cases from byte 16.
//! Resume binds a follow-up plan to the muted run ID in bytes 14–15.
//! Replies hold fault and cleanup at bytes 10 and 11, frames at bytes 12–15,
//! underruns at bytes 16–17, and the run ID at bytes 18–19. Reserved and
//! unused bytes must be zero.

use super::{Case, MAX_CASES, Plan, Route, Wave};
use crate::live::{REPORT_LEN, Report};

pub const OPCODE: u8 = 0x0b;
const REPLY_OPCODE: u8 = 0x8b;
const VERSION: u8 = 1;
const MAGIC: &[u8; 5] = b"BENCH";
const STATUS: u8 = 0;
const RUN: u8 = 1;
const STOP: u8 = 2;
const SESSION: u8 = 3;
const RESUME: u8 = 4;
const CASES_START: usize = 16;
const CASE_LEN: usize = 8;
const REPLY_END: usize = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Request {
    Status,
    Run(Plan),
    Session(Plan),
    Resume(Plan, u16),
    Stop,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum State {
    Idle = 0,
    Playing = 1,
    Complete = 2,
    Fault = 3,
    Rejected = 4,
    Muted = 5,
    /// Readbacks and cleanup passed after 100 ms without PDN_DONE.
    Timed = 6,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Status {
    pub state: State,
    pub frames: u32,
    pub fault: u8,
    pub cleanup: u8,
    pub underruns: u16,
    pub run_id: u16,
}

fn header(opcode: u8, seq: u16) -> Report {
    let mut report = [0; REPORT_LEN];
    let [lo, hi] = seq.to_le_bytes();
    report[..4].copy_from_slice(&[VERSION, opcode, lo, hi]);
    report[4..9].copy_from_slice(MAGIC);
    report
}

fn read_header(report: &Report, opcode: u8) -> Option<u16> {
    (report[0] == VERSION && report[1] == opcode && &report[4..9] == MAGIC)
        .then_some(u16::from_le_bytes([report[2], report[3]]))
}

fn all_zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|&byte| byte == 0)
}

pub fn encode(seq: u16, req: Request) -> Report {
    let mut report = header(OPCODE, seq);
    report[9] = match req {
        Request::Status => STATUS,
        Request::Run(plan) | Request::Session(plan) | Request::Resume(plan, _) => {
            report[10] = plan.cases().len() as u8;
            report[12..14].copy_from_slice(&plan.gap_ms().to_le_bytes());
            for (slot, case) in report[CASES_START..]
                .as_chunks_mut::<CASE_LEN>()
                .0
                .iter_mut()
                .zip(plan.cases())
            {
                let [hz_lo, hz_hi] = case.hz.to_le_bytes();
                let [ms_lo, ms_hi] = case.ms.to_le_bytes();
                *slot = [
                    case.wave as u8,
                    case.route as u8,
                    hz_lo,
                    hz_hi,
                    case.attenuation,
                    0,
                    ms_lo,
                    ms_hi,
                ];
            }
            match req {
                Request::Resume(_, id) => {
                    report[14..16].copy_from_slice(&id.to_le_bytes());
                    RESUME
                }
                Request::Session(_) => SESSION,
                _ => RUN,
            }
        }
        Request::Stop => STOP,
    };
    report
}

pub fn decode(report: &Report) -> Option<(u16, Request)> {
    let seq = read_header(report, OPCODE)?;
    let request = match report[9] {
        STATUS if all_zero(&report[10..]) => Request::Status,
        RUN | SESSION | RESUME => {
            let plan = decode_plan(report)?;
            match report[9] {
                RESUME => Request::Resume(plan, u16::from_le_bytes([report[14], report[15]])),
                SESSION => Request::Session(plan),
                _ => Request::Run(plan),
            }
        }
        STOP if all_zero(&report[10..]) => Request::Stop,
        _ => return None,
    };
    Some((seq, request))
}

fn decode_plan(report: &Report) -> Option<Plan> {
    let count = usize::from(report[10]);
    if !(1..=MAX_CASES).contains(&count)
        || report[11] != 0
        || (report[9] != RESUME && !all_zero(&report[14..16]))
        || !all_zero(&report[CASES_START + count * CASE_LEN..])
    {
        return None;
    }

    let mut cases = [Case::REFERENCE; MAX_CASES];
    for (
        case,
        &[
            wave,
            route,
            hz_lo,
            hz_hi,
            attenuation,
            reserved,
            ms_lo,
            ms_hi,
        ],
    ) in cases[..count]
        .iter_mut()
        .zip(report[CASES_START..].as_chunks::<CASE_LEN>().0)
    {
        if reserved != 0 {
            return None;
        }
        *case = Case {
            wave: match wave {
                0 => Wave::Silence,
                1 => Wave::Sine,
                2 => Wave::Square,
                3 => Wave::Triangle,
                4 => Wave::Saw,
                5 => Wave::White,
                6 => Wave::Pink,
                7 => Wave::Brown,
                8 => Wave::Linear,
                9 => Wave::Log,
                _ => return None,
            },
            route: match route {
                0 => Route::Stereo,
                1 => Route::Left,
                2 => Route::Right,
                3 => Route::Anti,
                _ => return None,
            },
            hz: u16::from_le_bytes([hz_lo, hz_hi]),
            attenuation,
            ms: u16::from_le_bytes([ms_lo, ms_hi]),
        };
    }
    Plan::new(
        &cases[..count],
        u16::from_le_bytes([report[12], report[13]]),
    )
}

pub fn reply(seq: u16, status: Status) -> Report {
    let mut report = header(REPLY_OPCODE, seq);
    report[9] = status.state as u8;
    report[10] = status.fault;
    report[11] = status.cleanup;
    report[12..16].copy_from_slice(&status.frames.to_le_bytes());
    report[16..18].copy_from_slice(&status.underruns.to_le_bytes());
    report[18..20].copy_from_slice(&status.run_id.to_le_bytes());
    report
}

pub fn parse(report: &Report, seq: u16) -> Option<Status> {
    if read_header(report, REPLY_OPCODE) != Some(seq) || !all_zero(&report[REPLY_END..]) {
        return None;
    }
    let state = match report[9] {
        0 => State::Idle,
        1 => State::Playing,
        2 => State::Complete,
        3 => State::Fault,
        4 => State::Rejected,
        5 => State::Muted,
        6 => State::Timed,
        _ => return None,
    };
    Some(Status {
        state,
        fault: report[10],
        cleanup: report[11],
        frames: u32::from_le_bytes(report[12..16].try_into().ok()?),
        underruns: u16::from_le_bytes([report[16], report[17]]),
        run_id: u16::from_le_bytes([report[18], report[19]]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEQ: u16 = 0xabcd;
    const CASE: Case = Case {
        wave: Wave::Log,
        route: Route::Anti,
        hz: 20_000,
        attenuation: 60,
        ms: 750,
    };

    fn run() -> Request {
        Request::Run(Plan::new(&[CASE, CASE], 500).unwrap())
    }

    #[test]
    fn requests_match_fixed_vectors() {
        for (request, command) in [
            (Request::Status, 0),
            (run(), 1),
            (Request::Stop, 2),
            (Request::Session(Plan::new(&[CASE, CASE], 500).unwrap()), 3),
        ] {
            let mut expected = [0; 64];
            expected[..9].copy_from_slice(b"\x01\x0b\xcd\xabBENCH");
            expected[9] = command;
            if command == 1 || command == 3 {
                expected[10..16].copy_from_slice(&[2, 0, 0xf4, 1, 0, 0]);
                let case = [9, 3, 0x20, 0x4e, 60, 0, 0xee, 2];
                expected[16..24].copy_from_slice(&case);
                expected[24..32].copy_from_slice(&case);
            }
            assert_eq!(encode(SEQ, request), expected);
            assert_eq!(decode(&expected), Some((SEQ, request)));
        }
    }

    #[test]
    fn full_report_and_all_case_discriminants_round_trip() {
        let waves = [
            Wave::Silence,
            Wave::Sine,
            Wave::Square,
            Wave::Triangle,
            Wave::Saw,
            Wave::White,
            Wave::Pink,
            Wave::Brown,
            Wave::Linear,
            Wave::Log,
        ];
        let routes = [Route::Stereo, Route::Left, Route::Right, Route::Anti];
        for (i, wave) in waves.into_iter().enumerate() {
            let case = Case {
                wave,
                route: routes[i % routes.len()],
                hz: 20,
                attenuation: 18,
                ms: 25,
            };
            let request = Request::Run(Plan::new(&[case; 6], 0).unwrap());
            let report = encode(SEQ, request);
            assert_eq!(
                report[56..64],
                [i as u8, (i % 4) as u8, 20, 0, 18, 0, 25, 0]
            );
            assert_eq!(decode(&report), Some((SEQ, request)));
        }
    }

    #[test]
    fn requests_reject_bad_header_reserved_bytes_and_padding() {
        for request in [Request::Status, run(), Request::Stop] {
            let report = encode(SEQ, request);
            for offset in (0..2).chain(4..9) {
                let mut malformed = report;
                malformed[offset] ^= 0x80;
                assert_eq!(decode(&malformed), None, "header byte {offset}");
            }
            let mut malformed = report;
            malformed[9] = 5;
            assert_eq!(decode(&malformed), None);
            let padding = if request == run() { 32 } else { 10 };
            for offset in padding..64 {
                let mut malformed = report;
                malformed[offset] = 1;
                assert_eq!(decode(&malformed), None, "padding byte {offset}");
            }
        }

        let report = encode(SEQ, run());
        for offset in [11, 14, 15, 21, 29] {
            let mut malformed = report;
            malformed[offset] = 1;
            assert_eq!(decode(&malformed), None, "reserved byte {offset}");
        }
    }

    #[test]
    fn run_rejects_invalid_counts_fields_and_total_duration() {
        let report = encode(SEQ, run());
        for (offset, value) in [(10, 0), (10, 7), (10, 255)] {
            let mut malformed = report;
            malformed[offset] = value;
            assert_eq!(decode(&malformed), None);
        }

        let case = Case { ms: 25, ..CASE };
        let report = encode(SEQ, Request::Run(Plan::new(&[case], 0).unwrap()));
        for (offset, value) in [(16, 10), (17, 4), (20, 17), (20, 61), (22, 24)] {
            let mut malformed = report;
            malformed[offset] = value;
            assert_eq!(decode(&malformed), None, "invalid byte {offset}");
        }
        for (offset, value) in [(12, 501u16), (18, 19), (18, 20_001), (22, 2001)] {
            let mut malformed = report;
            malformed[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
            assert_eq!(decode(&malformed), None, "invalid field at {offset}");
        }

        let mut malformed = encode(SEQ, run());
        malformed[30..32].copy_from_slice(&751u16.to_le_bytes());
        assert_eq!(decode(&malformed), None);
    }

    #[test]
    fn status_replies_match_fixed_vectors() {
        for (code, state) in [
            State::Idle,
            State::Playing,
            State::Complete,
            State::Fault,
            State::Rejected,
            State::Muted,
            State::Timed,
        ]
        .into_iter()
        .enumerate()
        {
            let status = Status {
                state,
                frames: 0x7654_3210,
                fault: 0xa5,
                cleanup: 0x5a,
                underruns: 0x1234,
                run_id: 0x5678,
            };
            let mut expected = [0; 64];
            expected[..9].copy_from_slice(b"\x01\x8b\xcd\xabBENCH");
            expected[9..20].copy_from_slice(&[
                code as u8, 0xa5, 0x5a, 0x10, 0x32, 0x54, 0x76, 0x34, 0x12, 0x78, 0x56,
            ]);
            assert_eq!(reply(SEQ, status), expected);
            assert_eq!(parse(&expected, SEQ), Some(status));
            assert_eq!(parse(&expected, SEQ ^ 0x0100), None);
            assert_eq!(decode(&expected), None);
        }
    }

    #[test]
    fn reply_rejects_bad_header_state_and_padding() {
        let mut report = [0; 64];
        report[..9].copy_from_slice(b"\x01\x8b\xcd\xabBENCH");
        for offset in (0..10).chain(20..64) {
            let mut malformed = report;
            malformed[offset] ^= 0x80;
            assert_eq!(parse(&malformed, SEQ), None, "invalid byte {offset}");
        }
        assert_eq!(parse(&encode(SEQ, Request::Status), SEQ), None);
    }
}
