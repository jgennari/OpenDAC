use core::cmp::Ordering;

use super::Tags;

const UNKNOWN_ARTIST: &str = "Unknown Artist";
const UNKNOWN_ALBUM: &str = "Unknown Album";
const UNKNOWN_TRACK: &str = "Unknown Track";

/// Library-scoped identity. The caller owns path resolution and mount lifetime.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct PathId(pub u64);

impl PathId {
    /// FNV-1a over canonical path bytes. A caller using hashes must detect
    /// collisions or supply unique volume-scoped IDs directly.
    pub fn from_bytes(path: &[u8]) -> Self {
        let mut hash = 0xcbf29ce484222325_u64;
        for &byte in path {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        Self(hash)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Album<'a> {
    pub title: &'a str,
    pub artist: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Track<'a> {
    pub id: PathId,
    pub title: &'a str,
    pub artist: &'a str,
    pub album: Album<'a>,
    pub disc: Option<u16>,
    pub track: Option<u16>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IndexError {
    Full,
    TextFull,
    DuplicatePath,
}

#[derive(Clone, Copy)]
struct Text(u16);

impl Text {
    const EMPTY: Self = Self(0);
}

#[derive(Clone, Copy)]
struct Entry {
    title: Text,
    artist: Text,
    album: Text,
    album_artist: Text,
    disc: u16,
    track: u16,
}

impl Entry {
    const EMPTY: Self = Self {
        title: Text::EMPTY,
        artist: Text::EMPTY,
        album: Text::EMPTY,
        album_artist: Text::EMPTY,
        disc: 0,
        track: 0,
    };
}

/// Fixed-capacity storage with interned strings and three sorted slot arrays.
/// Both capacities must fit a u16. Insertion maintains all browse orders.
pub struct Index<const TRACKS: usize, const TEXT_BYTES: usize> {
    // Separate 8-byte IDs from 12-byte entries to avoid per-entry padding.
    ids: [PathId; TRACKS],
    entries: [Entry; TRACKS],
    by_title: [u16; TRACKS],
    by_album: [u16; TRACKS],
    by_artist: [u16; TRACKS],
    text: [u8; TEXT_BYTES],
    len: u16,
    text_used: u16,
}

impl<const TRACKS: usize, const TEXT_BYTES: usize> Index<TRACKS, TEXT_BYTES> {
    pub const fn new() -> Self {
        assert!(TRACKS <= u16::MAX as usize && TEXT_BYTES <= u16::MAX as usize);
        Self {
            ids: [PathId(0); TRACKS],
            entries: [Entry::EMPTY; TRACKS],
            by_title: [0; TRACKS],
            by_album: [0; TRACKS],
            by_artist: [0; TRACKS],
            text: [0; TEXT_BYTES],
            len: 0,
            text_used: 0,
        }
    }

    pub fn clear(&mut self) {
        self.len = 0;
        self.text_used = 0;
    }

    pub fn len(&self) -> usize {
        usize::from(self.len)
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn text_bytes_used(&self) -> usize {
        usize::from(self.text_used)
    }

    pub fn insert(&mut self, id: PathId, filename: &str, tags: Tags<'_>) -> Result<(), IndexError> {
        if self.ids[..self.len()].contains(&id) {
            return Err(IndexError::DuplicatePath);
        }
        let slot = self.len();
        if slot == TRACKS {
            return Err(IndexError::Full);
        }
        let checkpoint = self.text_used;
        match self.make_entry(filename, tags) {
            Ok(entry) => self.entries[slot] = entry,
            Err(error) => {
                self.text_used = checkpoint;
                return Err(error);
            }
        }
        self.ids[slot] = id;
        let new = slot as u16;
        let title_pos =
            self.by_title[..slot].partition_point(|&old| self.title_order(old, new).is_lt());
        let album_pos =
            self.by_album[..slot].partition_point(|&old| self.album_order(old, new).is_lt());
        let artist_pos = self.by_artist[..slot].partition_point(|&old| {
            name_order(self.album_artist(old), self.album_artist(new))
                .then_with(|| self.album_order(old, new))
                .is_lt()
        });
        insert_slot(&mut self.by_title, title_pos, slot);
        insert_slot(&mut self.by_album, album_pos, slot);
        insert_slot(&mut self.by_artist, artist_pos, slot);
        self.len += 1;
        Ok(())
    }

    pub fn track(&self, id: PathId) -> Option<Track<'_>> {
        let slot = self.ids[..self.len()].iter().position(|&old| old == id)?;
        Some(self.at(slot as u16))
    }

    pub fn tracks(&self) -> impl Iterator<Item = Track<'_>> + '_ {
        self.by_title[..self.len()]
            .iter()
            .map(|&slot| self.at(slot))
    }

    pub fn artists(&self) -> impl Iterator<Item = &str> + '_ {
        let slots = &self.by_artist[..self.len()];
        distinct(slots.iter().map(|&slot| self.album_artist(slot))).map(checked_text)
    }

    pub fn albums(&self) -> impl Iterator<Item = Album<'_>> + '_ {
        self.albums_in(&self.by_album[..self.len()])
    }

    pub fn artist_albums<'a>(&'a self, artist: &str) -> impl Iterator<Item = Album<'a>> + 'a {
        let slots = &self.by_artist[..self.len()];
        let artist = artist.as_bytes();
        let start =
            slots.partition_point(|&slot| name_order(self.album_artist(slot), artist).is_lt());
        let count = slots[start..].partition_point(|&slot| self.album_artist(slot) == artist);
        self.albums_in(&slots[start..start + count])
    }

    pub fn album_tracks<'a>(&'a self, album: Album<'_>) -> impl Iterator<Item = Track<'a>> + 'a {
        let slots = &self.by_album[..self.len()];
        let key = (album.title.as_bytes(), album.artist.as_bytes());
        let start =
            slots.partition_point(|&slot| album_name_order(self.album_key(slot), key).is_lt());
        let count = slots[start..].partition_point(|&slot| self.album_key(slot) == key);
        slots[start..start + count]
            .iter()
            .map(|&slot| self.at(slot))
    }

    fn albums_in<'a>(&'a self, slots: &'a [u16]) -> impl Iterator<Item = Album<'a>> + 'a {
        distinct(slots.iter().map(|&slot| self.album_key(slot))).map(|(title, artist)| Album {
            title: checked_text(title),
            artist: checked_text(artist),
        })
    }

    fn make_entry(&mut self, filename: &str, tags: Tags<'_>) -> Result<Entry, IndexError> {
        let title = super::trim_text(tags.title);
        Ok(Entry {
            title: self.intern(if title.is_empty() { filename } else { title })?,
            artist: self.intern(super::trim_text(tags.artist))?,
            album: self.intern(super::trim_text(tags.album))?,
            album_artist: self.intern(super::trim_text(tags.album_artist))?,
            disc: tags.disc.unwrap_or(0),
            track: tags.track.unwrap_or(0),
        })
    }

    fn intern(&mut self, value: &str) -> Result<Text, IndexError> {
        if value.is_empty() {
            return Ok(Text::EMPTY);
        }
        // Length prefixes keep deduplication inside the text budget.
        let used = self.text_bytes_used();
        let mut offset = 0;
        while offset < used {
            let len = u16::from_le_bytes([self.text[offset], self.text[offset + 1]]);
            let start = offset + 2;
            offset = start + usize::from(len);
            if self.text[start..offset] == *value.as_bytes() {
                return Ok(Text(start as u16));
            }
        }

        let len = u16::try_from(value.len()).map_err(|_| IndexError::TextFull)?;
        let start = used + 2;
        let end = start + usize::from(len);
        if end > TEXT_BYTES {
            return Err(IndexError::TextFull);
        }
        self.text[used..start].copy_from_slice(&len.to_le_bytes());
        self.text[start..end].copy_from_slice(value.as_bytes());
        self.text_used = end as u16;
        Ok(Text(start as u16))
    }

    fn title(&self, slot: u16) -> &[u8] {
        fallback(
            self.bytes(self.entries[usize::from(slot)].title),
            UNKNOWN_TRACK.as_bytes(),
        )
    }

    fn artist(&self, slot: u16) -> &[u8] {
        fallback(
            self.bytes(self.entries[usize::from(slot)].artist),
            UNKNOWN_ARTIST.as_bytes(),
        )
    }

    fn album_artist(&self, slot: u16) -> &[u8] {
        let artist = self.bytes(self.entries[usize::from(slot)].album_artist);
        if artist.is_empty() {
            self.artist(slot)
        } else {
            artist
        }
    }

    fn album_key(&self, slot: u16) -> (&[u8], &[u8]) {
        let title = self.bytes(self.entries[usize::from(slot)].album);
        (
            fallback(title, UNKNOWN_ALBUM.as_bytes()),
            self.album_artist(slot),
        )
    }

    fn title_order(&self, a: u16, b: u16) -> Ordering {
        name_order(self.title(a), self.title(b))
            .then_with(|| self.ids[usize::from(a)].cmp(&self.ids[usize::from(b)]))
    }

    fn album_order(&self, a: u16, b: u16) -> Ordering {
        album_name_order(self.album_key(a), self.album_key(b))
            .then_with(|| {
                let a = &self.entries[usize::from(a)];
                let b = &self.entries[usize::from(b)];
                a.disc
                    .max(1)
                    .cmp(&b.disc.max(1))
                    .then_with(|| track_number_order(a.track).cmp(&track_number_order(b.track)))
            })
            .then_with(|| self.title_order(a, b))
    }

    fn at(&self, slot: u16) -> Track<'_> {
        let entry = &self.entries[usize::from(slot)];
        let (album, album_artist) = self.album_key(slot);
        Track {
            id: self.ids[usize::from(slot)],
            title: checked_text(self.title(slot)),
            artist: checked_text(self.artist(slot)),
            album: Album {
                title: checked_text(album),
                artist: checked_text(album_artist),
            },
            disc: (entry.disc != 0).then_some(entry.disc),
            track: (entry.track != 0).then_some(entry.track),
        }
    }

    // Ordering only needs UTF-8 bytes. Validate when returning a string.
    fn bytes(&self, text: Text) -> &[u8] {
        let start = usize::from(text.0);
        if start == 0 {
            return &[];
        }
        let len = u16::from_le_bytes([self.text[start - 2], self.text[start - 1]]);
        &self.text[start..start + usize::from(len)]
    }
}

impl<const TRACKS: usize, const TEXT_BYTES: usize> Default for Index<TRACKS, TEXT_BYTES> {
    fn default() -> Self {
        Self::new()
    }
}

fn fallback<'a>(value: &'a [u8], missing: &'a [u8]) -> &'a [u8] {
    if value.is_empty() { missing } else { value }
}

fn insert_slot(order: &mut [u16], position: usize, slot: usize) {
    order.copy_within(position..slot, position + 1);
    order[position] = slot as u16;
}

fn distinct<T: Copy + Eq>(items: impl Iterator<Item = T>) -> impl Iterator<Item = T> {
    let mut last = None;
    items.filter(move |&value| last.replace(value) != Some(value))
}

fn checked_text(bytes: &[u8]) -> &str {
    core::str::from_utf8(bytes).unwrap()
}

fn name_order(a: &[u8], b: &[u8]) -> Ordering {
    a.iter()
        .map(|byte| byte.to_ascii_lowercase())
        .cmp(b.iter().map(|byte| byte.to_ascii_lowercase()))
        .then_with(|| a.cmp(b))
}

fn album_name_order(a: (&[u8], &[u8]), b: (&[u8], &[u8])) -> Ordering {
    name_order(a.0, b.0).then_with(|| name_order(a.1, b.1))
}

fn track_number_order(number: u16) -> u16 {
    // Move the missing sentinel (0) after all real track numbers.
    number.wrapping_sub(1)
}
