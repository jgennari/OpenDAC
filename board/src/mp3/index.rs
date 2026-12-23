//! Cooperative ID3v2.3/2.4 extraction for the board catalog.

use super::{audio_start, synchsafe};
use opendac::metadata::{Tags, clean_text_tag, track_number};

const SCAN_BYTES: u32 = 2 * 1024 * 1024;
const MAX_FRAMES: u8 = 64;
const TEXT_BYTES: usize = 128;
const IDS: [[u8; 4]; 6] = [*b"TIT2", *b"TPE1", *b"TALB", *b"TPE2", *b"TRCK", *b"TPOS"];

#[derive(Clone, Copy, PartialEq)]
enum State {
    Start,
    Header,
    Text(u8),
    Done,
    Invalid,
}

pub struct IndexScan {
    offset: u32,
    tag_end: u32,
    frame_end: u32,
    state: State,
    v24: bool,
    frames: u8,
    used: u8,
    token: [u8; 28],
    text: [[u8; TEXT_BYTES]; 4],
    lengths: [u8; 4],
    numbers: [Option<u16>; 2],
}

impl IndexScan {
    pub const EMPTY: Self = Self {
        offset: 0,
        tag_end: 0,
        frame_end: 0,
        state: State::Start,
        v24: false,
        frames: 0,
        used: 0,
        token: [0; 28],
        text: [[0; TEXT_BYTES]; 4],
        lengths: [0; 4],
        numbers: [None; 2],
    };

    pub fn reset(&mut self) {
        self.state = State::Start;
        self.offset = 0;
        self.frames = 0;
        self.used = 0;
        self.lengths = [0; 4];
        self.numbers = [None; 2];
    }

    pub fn next_sector(&self) -> Option<u32> {
        (!matches!(self.state, State::Done | State::Invalid)).then_some(self.offset & !511)
    }

    pub fn tags(&self) -> Option<Tags<'_>> {
        let value = |i: usize| {
            core::str::from_utf8(&self.text[i][..usize::from(self.lengths[i])]).unwrap_or("")
        };
        (self.state == State::Done).then(|| Tags {
            title: value(0),
            artist: value(1),
            album: value(2),
            album_artist: value(3),
            track: self.numbers[0],
            disc: self.numbers[1],
        })
    }

    #[inline(never)]
    pub fn read_sector(&mut self, data: &[u8], size: u32) {
        let Some(base) = self.next_sector() else {
            return;
        };
        if self.state == State::Start {
            self.start(data, size);
        }
        loop {
            let end = match self.state {
                State::Header => {
                    if self.frames == MAX_FRAMES
                        || self.tag_end - self.offset < 10 - u32::from(self.used)
                    {
                        self.state = State::Done;
                        return;
                    }
                    self.offset + 10 - u32::from(self.used)
                }
                State::Text(_) => self.frame_end,
                _ => return,
            };
            let available = data
                .get((self.offset - base) as usize..)
                .unwrap_or_default();
            if available.is_empty() {
                if data.len() < 512 {
                    self.state = State::Done;
                }
                return;
            }
            let start = usize::from(self.used);
            let n = available.len().min((end - self.offset) as usize);
            let buffer = match self.state {
                State::Text(field) if field < 4 => &mut self.text[usize::from(field)][..],
                _ => &mut self.token[..],
            };
            buffer[start..start + n].copy_from_slice(&available[..n]);
            self.offset += n as u32;
            self.used += n as u8;
            if self.offset == end {
                match self.state {
                    State::Text(field) => self.finish_text(usize::from(field)),
                    _ => self.frame_header(),
                }
                self.used = 0;
            }
        }
    }

    fn start(&mut self, data: &[u8], size: u32) {
        let Some(audio) = audio_start(data, size) else {
            self.state = State::Invalid;
            return;
        };
        self.state = State::Done;
        if audio == 0 || data[3] < 3 || data[5] & 0x80 != 0 {
            return;
        }
        self.v24 = data[3] == 4;
        self.tag_end = audio - u32::from(self.v24 && data[5] & 0x10 != 0) * 10;
        self.offset = 10;
        if data[5] & 0x40 != 0 {
            let Some(bytes) = data.get(10..).and_then(|tail| tail.first_chunk::<4>()) else {
                return;
            };
            let Some(bytes) = self
                .frame_size(*bytes)
                .and_then(|n| n.checked_add(if self.v24 { 0 } else { 4 }))
            else {
                return;
            };
            if bytes < if self.v24 { 6 } else { 10 } || bytes > self.tag_end - 10 {
                return;
            }
            self.offset += bytes;
        }
        self.tag_end = self.tag_end.min(SCAN_BYTES);
        if self.offset <= self.tag_end {
            self.state = State::Header;
        }
    }

    fn frame_size(&self, bytes: [u8; 4]) -> Option<u32> {
        if self.v24 {
            synchsafe(bytes)
        } else {
            Some(u32::from_be_bytes(bytes))
        }
    }

    fn frame_header(&mut self) {
        self.state = State::Done;
        let id = &self.token[..4];
        if !id
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return;
        }
        let Some(bytes) = self.frame_size(self.token[4..8].try_into().unwrap()) else {
            return;
        };
        if bytes == 0 || bytes > self.tag_end - self.offset {
            return;
        }
        self.frames += 1;
        self.frame_end = self.offset + bytes;
        if self.token[9] == 0
            && let Some(field) = IDS.iter().position(|key| key == id)
            && if field < 4 {
                self.lengths[field] == 0 && bytes <= TEXT_BYTES as u32
            } else {
                self.numbers[field - 4].is_none() && bytes <= self.token.len() as u32
            }
        {
            self.state = State::Text(field as u8);
        } else {
            self.offset = self.frame_end;
            self.state = State::Header;
        }
    }

    #[inline(never)]
    fn finish_text(&mut self, field: usize) {
        let mut utf8 = [0; TEXT_BYTES];
        let buffer = if field < 4 {
            &mut self.text[field][..]
        } else {
            &mut self.token[..]
        };
        if let Some(value) = decode_text(&buffer[..usize::from(self.used)], &mut utf8) {
            if field < 4 {
                self.lengths[field] = value.len() as u8;
                buffer[..value.len()].copy_from_slice(value.as_bytes());
            } else {
                self.numbers[field - 4] = track_number(value).filter(|&n| n != 0);
            }
        }
        self.state = State::Header;
    }
}

fn decode_text<'a>(data: &[u8], utf8: &'a mut [u8]) -> Option<&'a str> {
    let (&encoding, data) = data.split_first()?;
    if encoding == 3 || encoding == 0 && data.is_ascii() {
        let text = core::str::from_utf8(data).ok()?.trim_start_matches('\0');
        let text = clean_text_tag(text.split('\0').next()?)?;
        let output = utf8.get_mut(..text.len())?;
        output.copy_from_slice(text.as_bytes());
        return core::str::from_utf8(output).ok();
    }
    let (data, width, little) = match encoding {
        0 => (data, 1, false),
        1 => match data.first_chunk::<2>()? {
            [0xff, 0xfe] => (&data[2..], 2, true),
            [0xfe, 0xff] => (&data[2..], 2, false),
            _ => return None,
        },
        2 => (data, 2, false),
        _ => return None,
    };
    if width == 2 && data.len() % 2 != 0 {
        return None;
    }
    let units = data.chunks_exact(width).map(|unit| {
        if width == 1 {
            u16::from(unit[0])
        } else if little {
            u16::from_le_bytes([unit[0], unit[1]])
        } else {
            u16::from_be_bytes([unit[0], unit[1]])
        }
    });
    let mut len = 0;
    for unit in core::char::decode_utf16(units) {
        let ch = unit.ok()?;
        if ch == '\0' {
            if len != 0 {
                break;
            }
            continue;
        }
        let end = len + ch.len_utf8();
        ch.encode_utf8(utf8.get_mut(len..end)?);
        len = end;
    }
    clean_text_tag(core::str::from_utf8(&utf8[..len]).ok()?)
}
