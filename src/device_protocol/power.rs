//! Explicit quiescence over USB Control HID feature reports.

use super::{Report, VERSION, has_zero_padding, header};

pub const OPCODE: u8 = 0x1c;
const REPLY: u8 = OPCODE | 0x80;
const MAGIC: &[u8; 4] = b"PWR1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Status,
    Shutdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Stage {
    Running = 0,
    SilenceAudio = 1,
    FinishStorage = 2,
    BlankDisplay = 3,
    Quiesced = 4,
}

pub fn request(seq: u16, command: Command) -> Report {
    let mut report = header(OPCODE, seq);
    if command == Command::Shutdown {
        report[4] = 1;
        report[5..9].copy_from_slice(MAGIC);
    }
    report
}

pub fn command(report: &Report) -> Option<Command> {
    if report[..2] != [VERSION, OPCODE] {
        return None;
    }
    match report[4] {
        0 if has_zero_padding(report, 5) => Some(Command::Status),
        1 if &report[5..9] == MAGIC && has_zero_padding(report, 9) => Some(Command::Shutdown),
        _ => None,
    }
}

pub fn response(request: &Report, stage: Stage, blocked: bool) -> Report {
    let mut report = header(REPLY, super::sequence(request));
    report[4..8].copy_from_slice(MAGIC);
    report[8] = stage as u8;
    report[9] = u8::from(blocked);
    report
}
