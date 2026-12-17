use super::Tags;

pub const MAX_CHUNKS: usize = 128;
pub const MAX_TAG_BYTES: usize = 128;

const RIFF_ORIGIN: u64 = 8;
const _: () = assert!(MAX_CHUNKS <= u16::MAX as usize && MAX_TAG_BYTES <= u8::MAX as usize);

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
    // Offsets after the RIFF header are relative to byte 8. Even a
    // maximum-sized RIFF then fits in u32. The initial read starts at byte 0.
    // Before parsing RIFF, riff_end holds the available bytes after byte 8.
    riff_end: u32,
    list_end: u32,
    next_chunk: u32,
    next_item: u32,
    offset: u32,
    chunks: u16,
    needed: u16,
    filled: u16,
    state: State,
}

impl InfoReader {
    pub fn new(file_len: u64) -> Self {
        Self {
            info: WaveInfo::default(),
            buf: [0; MAX_TAG_BYTES],
            riff_end: file_len
                .saturating_sub(RIFF_ORIGIN)
                .min(u64::from(u32::MAX)) as u32,
            list_end: 0,
            next_chunk: 4,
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
            State::Riff if self.riff_end < 4 => return self.fail(InfoError::Truncated),
            _ => {}
        }
        let base = match self.state {
            State::Riff => 0,
            _ => RIFF_ORIGIN + u64::from(self.offset),
        };
        let dst = &mut self.buf[usize::from(self.filled)..usize::from(self.needed)];
        let count = read_at(base + u64::from(self.filled), dst).map_err(InfoError::Source)?;
        if count > dst.len() {
            return self.fail(InfoError::InvalidReadCount);
        }
        if count == 0 {
            return self.fail(InfoError::Truncated);
        }
        self.filled += count as u16;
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

    fn schedule(&mut self, state: State, offset: u32, needed: u16) {
        self.state = state;
        self.offset = offset;
        self.needed = needed;
        self.filled = 0;
    }

    fn header<E>(&mut self, state: State, start: u32, end: u32) -> Result<(), InfoError<E>> {
        if end.saturating_sub(start) < 8 {
            return Err(InfoError::InvalidRiff);
        }
        if usize::from(self.chunks) == MAX_CHUNKS {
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
                let size = self.chunk_size();
                if size > self.riff_end {
                    return Err(InfoError::Truncated);
                }
                self.riff_end = size;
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
                    self.list_end = start + size;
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
                    self.schedule(State::Value(field), start, size as u16);
                    Ok(())
                } else {
                    self.item()
                }
            }
            State::Value(field) => {
                self.info
                    .accept(field, &self.buf[..usize::from(self.needed)]);
                self.item()
            }
            State::Done | State::Failed => unreachable!(),
        }
    }

    fn chunk_size(&self) -> u32 {
        u32::from_le_bytes(self.buf[4..8].try_into().unwrap())
    }
}

fn padded_end<E>(start: u32, size: u32, parent_end: u32) -> Result<u32, InfoError<E>> {
    let Some(end) = start
        .checked_add(size)
        .and_then(|end| end.checked_add(size & 1))
    else {
        return Err(InfoError::InvalidRiff);
    };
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

impl<'a> Tags<'a> {
    /// Read complete INFO fields in the initial sector without seeking across PCM.
    /// A partial chunk, invalid text or oversized field leaves the fallback intact.
    pub fn wave_prefix(bytes: &'a [u8]) -> Self {
        Self::checked_wave_prefix(bytes, u32::MAX).unwrap_or_default()
    }

    /// Read tags from a sector belonging to a plausible RIFF/WAVE file.
    /// The enclosing RIFF must fit the known file length. Playback validates
    /// the audio format and data separately.
    pub fn checked_wave_prefix(bytes: &'a [u8], file_len: u32) -> Option<Self> {
        fn chunk<'a>(data: &mut &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
            let id = data.get(..4)?;
            let len = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?) as usize;
            let value = data[8..].get(..len)?;
            *data = data[8 + len..].get(len & 1..).unwrap_or_default();
            Some((id, value))
        }
        let mut tags = Self::default();
        if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            return None;
        }
        let end = u32::from_le_bytes(bytes[4..8].try_into().unwrap()).checked_add(8)?;
        if end < 12 || end > file_len {
            return None;
        }
        let mut data = &bytes[12..bytes.len().min(end as usize)];
        while let Some((id, list)) = chunk(&mut data) {
            if id != b"LIST" {
                continue;
            }
            let Some(mut fields) = list.strip_prefix(b"INFO") else {
                continue;
            };
            while let Some((id, raw)) = chunk(&mut fields) {
                if raw.len() > MAX_TAG_BYTES {
                    continue;
                }
                let Ok(value) =
                    core::str::from_utf8(raw.split(|&c| c == 0).next().unwrap_or_default())
                else {
                    continue;
                };
                let value = value.trim();
                if value.is_empty() || value.chars().any(char::is_control) {
                    continue;
                }
                match Field::from_id(id) {
                    Some(Field::Title) if tags.title.is_empty() => tags.title = value,
                    Some(Field::Artist) if tags.artist.is_empty() => tags.artist = value,
                    Some(Field::Album) if tags.album.is_empty() => tags.album = value,
                    Some(Field::AlbumArtist) if tags.album_artist.is_empty() => {
                        tags.album_artist = value
                    }
                    Some(Field::Disc) if tags.disc.is_none() => tags.disc = positive_number(value),
                    Some(Field::Track) if tags.track.is_none() => {
                        tags.track = positive_number(value)
                    }
                    _ => {}
                }
            }
        }
        Some(tags)
    }
}
