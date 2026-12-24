//! USB control exchanges 64-byte unnumbered HID feature reports.
//!
//! Each report starts with protocol version 1, an opcode, and a little-endian
//! sequence number. The opcode determines the payload length. All trailing
//! bytes are zero. Replies echo the request's sequence number.

pub mod battery;
pub mod crash;
pub mod diagnostic;
pub mod power;

use crate::ui::{Event, Framebuffer};

pub const USB_VID: u16 = 0x1209;
/// Shared, non-unique [pid.codes test PID](https://pid.codes/1209/0001/) for
/// private bench testing only. Use an assigned PID for manufacturing, sale, or
/// redistribution.
pub const USB_PID: u16 = 0x0001;
pub const USB_USAGE_PAGE: u16 = 0xff31;
pub const USB_USAGE: u16 = 0x01;
pub const USB_PRODUCT: &str = "OpenDAC Live";
pub const USB_MANUFACTURER: &str = "OpenDAC";

pub const REPORT_LEN: usize = 64;
pub const PAGE_LEN: usize = 32;
pub const PAGE_COUNT: u8 = 16;
pub const FRAME_LEN: usize = PAGE_COUNT as usize * PAGE_LEN;
pub const FLAG_OLED_HEALTHY: u8 = 1 << 0;
pub const FLAG_AUDIO_AVAILABLE: u8 = 1 << 1;

pub type Report = [u8; REPORT_LEN];

const VERSION: u8 = 1;
const STATUS_REQUEST: u8 = 0x01;
const INPUT_REQUEST: u8 = 0x02;
const PAGE_REQUEST: u8 = 0x03;
const STATUS_REPLY: u8 = 0x81;
const ACK_REPLY: u8 = 0x82;
const PAGE_REPLY: u8 = 0x83;
const ERROR_REPLY: u8 = 0xff;

const OLED_WIDTH: usize = 128;
const OLED_PAGE_HEIGHT: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Status,
    Input(Event),
    Page(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Status {
        revision: u32,
        flags: u8,
    },
    Page {
        revision: u32,
        index: u8,
        bytes: [u8; PAGE_LEN],
    },
    Ack,
    Error,
}

fn header(opcode: u8, seq: u16) -> Report {
    let [low, high] = seq.to_le_bytes();
    let mut report = [0; REPORT_LEN];
    report[..4].copy_from_slice(&[VERSION, opcode, low, high]);
    report
}

fn sequence(report: &Report) -> u16 {
    u16::from_le_bytes([report[2], report[3]])
}

fn has_zero_padding(report: &Report, payload_end: usize) -> bool {
    report[payload_end..].iter().all(|&byte| byte == 0)
}

/// Encode one host request. Out-of-range page indices are rejected by the device.
pub fn request(seq: u16, command: Command) -> Report {
    match command {
        Command::Status => header(STATUS_REQUEST, seq),
        Command::Input(event) => {
            let mut report = header(INPUT_REQUEST, seq);
            report[4] = match event {
                Event::Rotate(detents) => {
                    report[5..9].copy_from_slice(&detents.to_le_bytes());
                    1
                }
                Event::Select => 2,
                Event::Back => 3,
                Event::Play => 4,
                Event::Export => 5,
                Event::Previous => 6,
                Event::Next => 7,
                // Local wheel lifecycle events are outside the wire protocol.
                _ => 0,
            };
            report
        }
        Command::Page(index) => {
            let mut report = header(PAGE_REQUEST, seq);
            report[4] = index;
            report
        }
    }
}

/// Decode a reply matching the current request sequence.
pub fn reply(report: &Report, seq: u16) -> Option<Reply> {
    if report[0] != VERSION || sequence(report) != seq {
        return None;
    }

    let revision = u32::from_le_bytes(report[4..8].try_into().ok()?);
    match report[1] {
        STATUS_REPLY if has_zero_padding(report, 9) => Some(Reply::Status {
            revision,
            flags: report[8],
        }),
        PAGE_REPLY if report[8] < PAGE_COUNT && has_zero_padding(report, 9 + PAGE_LEN) => {
            Some(Reply::Page {
                revision,
                index: report[8],
                bytes: report[9..9 + PAGE_LEN].try_into().ok()?,
            })
        }
        ACK_REPLY if has_zero_padding(report, 4) => Some(Reply::Ack),
        ERROR_REPLY if has_zero_padding(report, 4) => Some(Reply::Error),
        _ => None,
    }
}

fn input(report: &Report) -> Option<Event> {
    if report[4] == 1 && has_zero_padding(report, 9) {
        return Some(Event::Rotate(i32::from_le_bytes(
            report[5..9].try_into().ok()?,
        )));
    }
    if !has_zero_padding(report, 5) {
        return None;
    }
    match report[4] {
        2 => Some(Event::Select),
        3 => Some(Event::Back),
        4 => Some(Event::Play),
        5 => Some(Event::Export),
        6 => Some(Event::Previous),
        7 => Some(Event::Next),
        _ => None,
    }
}

/// Handle one request against the supplied display snapshot.
/// Only a valid input request returns an event to apply.
pub fn serve(
    request: &Report,
    frame: &Framebuffer,
    revision: u32,
    flags: u8,
) -> (Report, Option<Event>) {
    let seq = sequence(request);
    if request[0] == VERSION {
        match request[1] {
            STATUS_REQUEST if has_zero_padding(request, 4) => {
                let mut report = header(STATUS_REPLY, seq);
                report[4..8].copy_from_slice(&revision.to_le_bytes());
                report[8] = flags;
                return (report, None);
            }
            INPUT_REQUEST => {
                if let Some(event) = input(request) {
                    return (header(ACK_REPLY, seq), Some(event));
                }
            }
            PAGE_REQUEST if request[4] < PAGE_COUNT && has_zero_padding(request, 5) => {
                let index = request[4];
                let mut report = header(PAGE_REPLY, seq);
                report[4..8].copy_from_slice(&revision.to_le_bytes());
                report[8] = index;
                let offset = usize::from(index) * PAGE_LEN;
                for (column, byte) in report[9..9 + PAGE_LEN].iter_mut().enumerate() {
                    let (x, y) = oled_column(offset + column);
                    for bit in 0..OLED_PAGE_HEIGHT {
                        *byte |= u8::from(frame.pixel(x, y + bit)) << bit;
                    }
                }
                return (report, None);
            }
            _ => {}
        }
    }
    (header(ERROR_REPLY, seq), None)
}

/// Rebuild a framebuffer from the sixteen display chunks in index order.
/// Each OLED page contains 128 consecutive columns, with the top pixel in bit 0.
pub fn framebuffer(bytes: &[u8; FRAME_LEN]) -> Framebuffer {
    let mut frame = Framebuffer::default();
    for (offset, &byte) in bytes.iter().enumerate() {
        let (x, y) = oled_column(offset);
        for bit in 0..OLED_PAGE_HEIGHT {
            if byte & (1 << bit) != 0 {
                frame.set(x, y + bit, true);
            }
        }
    }
    frame
}

fn oled_column(offset: usize) -> (usize, usize) {
    (offset % OLED_WIDTH, offset / OLED_WIDTH * OLED_PAGE_HEIGHT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_preserves_revision_and_flags_and_checks_sequence() {
        let seq = 0xbeef;
        let flags = FLAG_OLED_HEALTHY | FLAG_AUDIO_AVAILABLE;
        let (response, event) = serve(
            &request(seq, Command::Status),
            &Framebuffer::default(),
            0x89ab_cdef,
            flags,
        );
        assert_eq!(event, None);
        assert_eq!(
            &response[..9],
            &[1, 0x81, 0xef, 0xbe, 0xef, 0xcd, 0xab, 0x89, 3]
        );
        assert_eq!(
            reply(&response, seq),
            Some(Reply::Status {
                revision: 0x89ab_cdef,
                flags,
            })
        );
        assert_eq!(reply(&response, seq - 1), None);
    }

    #[test]
    fn physical_inputs_round_trip() {
        let frame = Framebuffer::default();
        for event in [
            Event::Rotate(i32::MIN),
            Event::Rotate(-1),
            Event::Rotate(0),
            Event::Rotate(i32::MAX),
            Event::Select,
            Event::Back,
            Event::Play,
            Event::Export,
            Event::Previous,
            Event::Next,
        ] {
            let (response, decoded) = serve(&request(0, Command::Input(event)), &frame, 0, 0);
            assert_eq!(reply(&response, 0), Some(Reply::Ack));
            assert_eq!(decoded, Some(event));
        }
    }

    #[test]
    fn malformed_requests_do_not_emit_events() {
        let frame = Framebuffer::default();
        let input = request(7, Command::Input(Event::Select));
        for (offset, byte) in [(0, 2), (1, 0x82), (4, 0xff), (5, 1), (63, 1)] {
            let mut malformed = input;
            malformed[offset] = byte;
            let (response, decoded) = serve(&malformed, &frame, 0, 0);
            assert_eq!(reply(&response, 7), Some(Reply::Error));
            assert_eq!(decoded, None);
        }
        for command in [Command::Page(PAGE_COUNT), Command::Page(u8::MAX)] {
            let (response, decoded) = serve(&request(7, command), &frame, 0, 0);
            assert_eq!(reply(&response, 7), Some(Reply::Error));
            assert_eq!(decoded, None);
        }
    }

    #[test]
    fn rejects_invalid_replies() {
        let request = request(11, Command::Page(0));
        let (page, _) = serve(&request, &Framebuffer::default(), 1, 0);
        for (offset, byte) in [(0, 2), (1, PAGE_REQUEST), (8, PAGE_COUNT), (41, 1)] {
            let mut malformed = page;
            malformed[offset] = byte;
            assert_eq!(reply(&malformed, 11), None);
        }
        assert_eq!(reply(&request, 11), None);
        assert_eq!(reply(&[0; REPORT_LEN], 0), None);
    }

    #[test]
    fn oled_bits_map_to_columns_across_chunks_and_pages() {
        let mut bytes = [0; FRAME_LEN];
        bytes[0] = 1;
        bytes[31] = 0x80;
        bytes[32] = 2;
        bytes[127] = 0x10;
        bytes[128] = 1;
        bytes[511] = 0x80;
        let frame = framebuffer(&bytes);

        for y in 0..32 {
            for x in 0..128 {
                assert_eq!(
                    frame.pixel(x, y),
                    matches!(
                        (x, y),
                        (0, 0) | (31, 7) | (32, 1) | (127, 4) | (0, 8) | (127, 31)
                    )
                );
            }
        }

        let revision = u32::MAX;
        for index in 0..PAGE_COUNT {
            let seq = u16::from(index);
            let (response, event) = serve(&request(seq, Command::Page(index)), &frame, revision, 0);
            assert_eq!(event, None);
            let offset = usize::from(index) * PAGE_LEN;
            assert_eq!(
                reply(&response, seq),
                Some(Reply::Page {
                    revision,
                    index,
                    bytes: bytes[offset..offset + PAGE_LEN].try_into().unwrap(),
                })
            );
        }
    }
}
