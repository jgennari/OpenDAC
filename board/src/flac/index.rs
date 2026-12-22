//! Cooperative Vorbis comment extraction for the board catalog.
use super::{StreamInfo, metadata_len};
use opendac::metadata::{Tags, clean_text_tag, track_number};

// Limit FAT traversal even when a block tells us to jump far into the file.
const SCAN_BYTES: u32 = 2 * 1024 * 1024;
const MAX_BLOCKS: u8 = 64;
const MAX_FIELDS: u32 = 256;
const TEXT_BYTES: usize = 128;
const KEYS: [&[u8]; 6] = [
    b"TITLE",
    b"ARTIST",
    b"ALBUM",
    b"ALBUMARTIST",
    b"TRACKNUMBER",
    b"DISCNUMBER",
];

#[derive(Clone, Copy, PartialEq)]
enum State {
    Start,
    Block,
    Vendor,
    Count,
    Field,
    Key,
    Value(u8),
    Done,
    Invalid,
}

/// The catalog owns one scanner. Only recognized values persist between
/// polls, so the shared sector can be reused for playback or another view.
pub struct IndexScan {
    offset: u32,
    block_end: u32,
    field_end: u32,
    state: State,
    blocks: u8,
    remaining: u16,
    used: u8,
    token: [u8; 11],
    text: [[u8; TEXT_BYTES]; 4],
    lengths: [u8; 4],
    numbers: [Option<u16>; 2],
}

impl IndexScan {
    pub const EMPTY: Self = Self {
        offset: 0,
        block_end: 0,
        field_end: 0,
        state: State::Start,
        blocks: 0,
        remaining: 0,
        used: 0,
        token: [0; 11],
        text: [[0; TEXT_BYTES]; 4],
        lengths: [0; 4],
        numbers: [None; 2],
    };

    pub fn reset(&mut self) {
        self.state = State::Start;
        self.offset = 0;
        self.blocks = 0;
        self.used = 0;
        self.lengths = [0; 4];
        self.numbers = [None; 2];
    }

    /// Aligned file offset for the next poll, or None once indexing is done.
    pub fn next_sector(&self) -> Option<u32> {
        (!matches!(self.state, State::Done | State::Invalid)).then_some(self.offset & !511)
    }

    pub fn tags(&self) -> Option<Tags<'_>> {
        let text = |i: usize| {
            core::str::from_utf8(&self.text[i][..usize::from(self.lengths[i])]).unwrap_or("")
        };
        (self.state == State::Done).then(|| Tags {
            title: text(0),
            artist: text(1),
            album: text(2),
            album_artist: text(3),
            track: self.numbers[0],
            disc: self.numbers[1],
        })
    }

    /// Process one sector from the offset returned by next_sector. Payloads
    /// that cannot contribute tags are skipped by offset, including artwork.
    #[inline(never)]
    pub fn read_sector(&mut self, data: &[u8], size: u32) {
        let Some(base) = self.next_sector() else {
            return;
        };
        if self.state == State::Start {
            self.state = if size <= 42 || StreamInfo::parse(data).is_none() {
                State::Invalid
            } else if data[4] & 128 != 0 {
                State::Done
            } else {
                State::Block
            };
            self.offset = 42;
        }
        while !matches!(self.state, State::Done | State::Invalid) {
            if self.offset >= SCAN_BYTES {
                self.state = State::Done;
                return;
            }
            if matches!(self.state, State::Vendor | State::Count | State::Field)
                && self.block_end - self.offset < 4 - u32::from(self.used)
            {
                self.state = State::Done;
                return;
            }
            if self.state == State::Block
                && size.saturating_sub(self.offset) < 4 - u32::from(self.used)
            {
                self.state = State::Invalid;
                return;
            }
            let at = (self.offset - base) as usize;
            let available = data.get(at..).unwrap_or_default();
            if available.is_empty() {
                if data.len() < 512 {
                    self.state = State::Invalid;
                }
                return;
            }
            match self.state {
                State::Block => {
                    let Some(header) = self.word(available) else {
                        return;
                    };
                    let kind = header[0] & 127;
                    let end = self.offset + metadata_len(&header) as u32;
                    if end >= size || matches!(kind, 0 | 127) {
                        self.state = State::Invalid;
                    } else if kind == 4 {
                        self.block_end = end;
                        self.state = State::Vendor;
                    } else if header[0] & 128 != 0 || self.blocks == MAX_BLOCKS - 1 {
                        self.state = State::Done;
                    } else {
                        self.blocks += 1;
                        self.offset = end;
                    }
                }
                State::Vendor | State::Count | State::Field => {
                    let Some(word) = self.word(available) else {
                        return;
                    };
                    let value = u32::from_le_bytes(word);
                    if self.state == State::Count {
                        self.remaining = value.min(MAX_FIELDS) as u16;
                        self.state = if value == 0 {
                            State::Done
                        } else {
                            State::Field
                        };
                    } else if value > self.block_end - self.offset {
                        self.state = State::Done;
                    } else if self.state == State::Vendor {
                        self.offset += value;
                        self.state = State::Count;
                    } else {
                        self.field_end = self.offset + value;
                        self.state = State::Key;
                        if value == 0 {
                            self.next_field();
                        }
                    }
                }
                State::Key => {
                    let byte = available[0];
                    self.offset += 1;
                    if byte == b'=' {
                        self.start_value();
                    } else if usize::from(self.used) == self.token.len()
                        || self.offset == self.field_end
                    {
                        self.next_field();
                    } else {
                        self.token[usize::from(self.used)] = byte;
                        self.used += 1;
                    }
                }
                State::Value(field) => {
                    let field = usize::from(field);
                    let n = available.len().min((self.field_end - self.offset) as usize);
                    let start = usize::from(self.used);
                    let buffer = if field < 4 {
                        &mut self.text[field][..]
                    } else {
                        &mut self.token[..]
                    };
                    buffer[start..start + n].copy_from_slice(&available[..n]);
                    self.used += n as u8;
                    self.offset += n as u32;
                    if self.offset == self.field_end {
                        if let Some(value) = core::str::from_utf8(&buffer[..start + n])
                            .ok()
                            .and_then(clean_text_tag)
                        {
                            if field < 4 {
                                let skip = value.as_ptr() as usize - buffer.as_ptr() as usize;
                                let len = value.len();
                                buffer.copy_within(skip..skip + len, 0);
                                self.lengths[field] = len as u8;
                            } else {
                                self.numbers[field - 4] = track_number(value).filter(|&n| n > 0);
                            }
                        }
                        self.next_field();
                    }
                }
                _ => return,
            }
        }
    }

    fn word(&mut self, data: &[u8]) -> Option<[u8; 4]> {
        let used = usize::from(self.used);
        let n = data.len().min(4 - used);
        self.token[used..used + n].copy_from_slice(&data[..n]);
        self.offset += n as u32;
        if used + n < 4 {
            self.used += n as u8;
            return None;
        }
        self.used = 0;
        self.token[..4].try_into().ok()
    }

    fn start_value(&mut self) {
        let len = (self.field_end - self.offset) as usize;
        if len != 0
            && let Some(field) = KEYS
                .iter()
                .position(|key| key.eq_ignore_ascii_case(&self.token[..usize::from(self.used)]))
            && if field < 4 {
                self.lengths[field] == 0 && len <= TEXT_BYTES
            } else {
                self.numbers[field - 4].is_none() && len <= self.token.len()
            }
        {
            self.state = State::Value(field as u8);
            self.used = 0;
        } else {
            self.next_field();
        }
    }

    fn next_field(&mut self) {
        self.offset = self.field_end;
        self.used = 0;
        self.remaining -= 1;
        self.state = if self.remaining == 0 {
            State::Done
        } else {
            State::Field
        };
    }
}
