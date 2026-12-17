use super::Tags;

pub const MAX_CHUNKS: usize = 128;
pub const MAX_TAG_BYTES: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InfoError<E> {
    Source(E),
    InvalidReadCount,
    Truncated,
    InvalidRiff,
    TooManyChunks,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WaveInfo {
    title: TagText,
    artist: TagText,
    album: TagText,
    album_artist: TagText,
    disc: Option<u16>,
    track: Option<u16>,
}

impl WaveInfo {
    pub fn tags(&self) -> Tags<'_> {
        Tags {
            title: self.title.as_str(),
            artist: self.artist.as_str(),
            album: self.album.as_str(),
            album_artist: self.album_artist.as_str(),
            disc: self.disc,
            track: self.track,
        }
    }

    fn accept(&mut self, field: Field, bytes: &[u8]) {
        let end = bytes
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(bytes.len());
        let Ok(text) = core::str::from_utf8(&bytes[..end]) else {
            return;
        };
        let text = text.trim();
        if text.is_empty() || text.chars().any(char::is_control) {
            return;
        }
        match field {
            Field::Title => self.title.set_first(text),
            Field::Artist => self.artist.set_first(text),
            Field::Album => self.album.set_first(text),
            Field::AlbumArtist => self.album_artist.set_first(text),
            Field::Disc => self.disc = self.disc.or_else(|| positive_number(text)),
            Field::Track => self.track = self.track.or_else(|| positive_number(text)),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TagText {
    bytes: [u8; MAX_TAG_BYTES],
    len: u8,
}

impl Default for TagText {
    fn default() -> Self {
        Self {
            bytes: [0; MAX_TAG_BYTES],
            len: 0,
        }
    }
}

impl TagText {
    fn set_first(&mut self, value: &str) {
        if self.len == 0 {
            self.bytes[..value.len()].copy_from_slice(value.as_bytes());
            self.len = value.len() as u8;
        }
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap()
    }
}

fn positive_number(text: &str) -> Option<u16> {
    fn parse(s: &str) -> Option<u16> {
        if !s.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        s.parse().ok().filter(|&n| n != 0)
    }

    match text.split_once('/') {
        Some((value, total)) => {
            parse(total.trim())?;
            parse(value.trim())
        }
        None => parse(text),
    }
}

#[derive(Clone, Copy)]
enum Field {
    Title,
    Artist,
    Album,
    AlbumArtist,
    Disc,
    Track,
}

impl Field {
    fn from_id(id: &[u8]) -> Option<Self> {
        match id {
            b"INAM" => Some(Self::Title),
            b"IART" => Some(Self::Artist),
            b"IPRD" => Some(Self::Album),
            b"IAAR" | b"aART" => Some(Self::AlbumArtist),
            b"IDIS" | b"TPOS" => Some(Self::Disc),
            b"ITRK" | b"IPRT" | b"TRCK" => Some(Self::Track),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum State {
    Riff,
    Chunk,
    ListType,
    Item,
    Value(Field),
    Done,
    Failed,
}

/// Resumable scan that reads only headers and recognized bounded tag values.
/// Offsets are relative to the start of the file.
pub struct InfoReader {
    info: WaveInfo,
    buf: [u8; MAX_TAG_BYTES],
    file_len: u64,
    riff_end: u64,
    list_end: u64,
    next_chunk: u64,
    next_item: u64,
    offset: u64,
    chunks: usize,
    needed: usize,
    filled: usize,
    state: State,
}

impl InfoReader {
    pub fn new(file_len: u64) -> Self {
        Self {
            info: WaveInfo::default(),
            buf: [0; MAX_TAG_BYTES],
            file_len,
            riff_end: 0,
            list_end: 0,
            next_chunk: 12,
            next_item: 0,
            offset: 0,
            chunks: 0,
            needed: 12,
            filled: 0,
            state: State::Riff,
        }
    }

    pub fn info(&self) -> Option<&WaveInfo> {
        matches!(self.state, State::Done).then_some(&self.info)
    }

    /// Perform at most one read. Successful short reads resume on the next
    /// step. A source error can be retried at the same offset. Structural
    /// errors end the scan and require a new reader.
    pub fn step<E>(
        &mut self,
        mut read_at: impl FnMut(u64, &mut [u8]) -> Result<usize, E>,
    ) -> Result<bool, InfoError<E>> {
        match self.state {
            State::Done => return Ok(true),
            State::Failed => return Err(InfoError::Failed),
            State::Riff if self.file_len < 12 => return self.fail(InfoError::Truncated),
            _ => {}
        }
        let dst = &mut self.buf[self.filled..self.needed];
        let count = read_at(self.offset + self.filled as u64, dst).map_err(InfoError::Source)?;
        if count > dst.len() {
            return self.fail(InfoError::InvalidReadCount);
        }
        if count == 0 {
            return self.fail(InfoError::Truncated);
        }
        self.filled += count;
        if self.filled < self.needed {
            return Ok(false);
        }

        match self.consume() {
            Ok(()) => Ok(matches!(self.state, State::Done)),
            Err(error) => self.fail(error),
        }
    }

    fn fail<E>(&mut self, error: InfoError<E>) -> Result<bool, InfoError<E>> {
        self.state = State::Failed;
        Err(error)
    }

    fn schedule(&mut self, state: State, offset: u64, needed: usize) {
        self.state = state;
        self.offset = offset;
        self.needed = needed;
        self.filled = 0;
    }

    fn header<E>(&mut self, state: State, start: u64, end: u64) -> Result<(), InfoError<E>> {
        if start + 8 > end {
            return Err(InfoError::InvalidRiff);
        }
        if self.chunks == MAX_CHUNKS {
            return Err(InfoError::TooManyChunks);
        }
        self.chunks += 1;
        self.schedule(state, start, 8);
        Ok(())
    }

    fn top<E>(&mut self) -> Result<(), InfoError<E>> {
        if self.next_chunk == self.riff_end {
            self.state = State::Done;
            return Ok(());
        }
        self.header(State::Chunk, self.next_chunk, self.riff_end)
    }

    fn item<E>(&mut self) -> Result<(), InfoError<E>> {
        if self.next_item == self.list_end {
            return self.top();
        }
        self.header(State::Item, self.next_item, self.list_end)
    }

    fn consume<E>(&mut self) -> Result<(), InfoError<E>> {
        match self.state {
            State::Riff => {
                if &self.buf[..4] != b"RIFF" || &self.buf[8..12] != b"WAVE" {
                    return Err(InfoError::InvalidRiff);
                }
                self.riff_end = 8 + u64::from(self.chunk_size());
                if self.riff_end > self.file_len {
                    return Err(InfoError::Truncated);
                }
                self.top()
            }
            State::Chunk => {
                let size = self.chunk_size();
                let start = self.offset + 8;
                self.next_chunk = padded_end(start, size, self.riff_end)?;
                if &self.buf[..4] == b"LIST" {
                    if size < 4 {
                        return Err(InfoError::InvalidRiff);
                    }
                    self.list_end = start + u64::from(size);
                    self.schedule(State::ListType, start, 4);
                    Ok(())
                } else {
                    self.top()
                }
            }
            State::ListType => {
                if &self.buf[..4] == b"INFO" {
                    self.next_item = self.offset + 4;
                    self.item()
                } else {
                    self.top()
                }
            }
            State::Item => {
                let size = self.chunk_size();
                let start = self.offset + 8;
                self.next_item = padded_end(start, size, self.list_end)?;
                if (1..=MAX_TAG_BYTES as u32).contains(&size)
                    && let Some(field) = Field::from_id(&self.buf[..4])
                {
                    self.schedule(State::Value(field), start, size as usize);
                    Ok(())
                } else {
                    self.item()
                }
            }
            State::Value(field) => {
                self.info.accept(field, &self.buf[..self.needed]);
                self.item()
            }
            State::Done | State::Failed => unreachable!(),
        }
    }

    fn chunk_size(&self) -> u32 {
        u32::from_le_bytes(self.buf[4..8].try_into().unwrap())
    }
}

fn padded_end<E>(start: u64, size: u32, parent_end: u64) -> Result<u64, InfoError<E>> {
    let end = start + u64::from(size) + u64::from(size & 1);
    if end > parent_end {
        return Err(InfoError::InvalidRiff);
    }
    Ok(end)
}

pub fn read_wave_info<E>(
    file_len: u64,
    mut read_at: impl FnMut(u64, &mut [u8]) -> Result<usize, E>,
) -> Result<WaveInfo, InfoError<E>> {
    let mut reader = InfoReader::new(file_len);
    while !reader.step(&mut read_at)? {}
    Ok(reader.info)
}
