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
    id: PathId,
    title: Text,
    artist: Text,
    album: Text,
    album_artist: Text,
    disc: u16,
    track: u16,
}

impl Entry {
    const EMPTY: Self = Self {
        id: PathId(0),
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
        if self.entries[..self.len()]
            .iter()
            .any(|entry| entry.id == id)
        {
            return Err(IndexError::DuplicatePath);
        }
        let slot = self.len();
        if slot == TRACKS {
            return Err(IndexError::Full);
        }
        let checkpoint = self.text_used;
        match self.make_entry(id, filename, tags) {
            Ok(entry) => self.entries[slot] = entry,
            Err(error) => {
                self.text_used = checkpoint;
                return Err(error);
            }
        }
        let new = self.at(slot as u16);
        let title_pos =
            self.by_title[..slot].partition_point(|&old| title_order(self.at(old), new).is_lt());
        let album_pos =
            self.by_album[..slot].partition_point(|&old| album_order(self.at(old), new).is_lt());
        let artist_pos = self.by_artist[..slot].partition_point(|&old| {
            let old = self.at(old);
            name_order(old.album.artist, new.album.artist)
                .then_with(|| album_order(old, new))
                .is_lt()
        });
        insert_slot(&mut self.by_title, title_pos, slot);
        insert_slot(&mut self.by_album, album_pos, slot);
        insert_slot(&mut self.by_artist, artist_pos, slot);
        self.len += 1;
        Ok(())
    }

    pub fn track(&self, id: PathId) -> Option<Track<'_>> {
        let slot = self.entries[..self.len()]
            .iter()
            .position(|entry| entry.id == id)?;
        Some(self.at(slot as u16))
    }

    pub fn tracks(&self) -> impl Iterator<Item = Track<'_>> + '_ {
        self.by_title[..self.len()]
            .iter()
            .map(|&slot| self.at(slot))
    }

    pub fn artists(&self) -> impl Iterator<Item = &str> + '_ {
        distinct(
            self.by_artist[..self.len()]
                .iter()
                .map(|&slot| self.at(slot).album.artist),
        )
    }

    pub fn albums(&self) -> impl Iterator<Item = Album<'_>> + '_ {
        distinct(
            self.by_album[..self.len()]
                .iter()
                .map(|&slot| self.at(slot).album),
        )
    }

    pub fn artist_albums<'a>(&'a self, artist: &str) -> impl Iterator<Item = Album<'a>> + 'a {
        let slots = &self.by_artist[..self.len()];
        let start =
            slots.partition_point(|&slot| name_order(self.at(slot).album.artist, artist).is_lt());
        let count = slots[start..].partition_point(|&slot| self.at(slot).album.artist == artist);
        distinct(
            slots[start..start + count]
                .iter()
                .map(|&slot| self.at(slot).album),
        )
    }

    pub fn album_tracks<'a>(&'a self, album: Album<'_>) -> impl Iterator<Item = Track<'a>> + 'a {
        let slots = &self.by_album[..self.len()];
        let start =
            slots.partition_point(|&slot| album_name_order(self.at(slot).album, album).is_lt());
        let count = slots[start..].partition_point(|&slot| self.at(slot).album == album);
        slots[start..start + count]
            .iter()
            .map(|&slot| self.at(slot))
    }

    fn make_entry(
        &mut self,
        id: PathId,
        filename: &str,
        tags: Tags<'_>,
    ) -> Result<Entry, IndexError> {
        Ok(Entry {
            id,
            title: self.intern(fallback(tags.title.trim(), filename))?,
            artist: self.intern(tags.artist.trim())?,
            album: self.intern(tags.album.trim())?,
            album_artist: self.intern(tags.album_artist.trim())?,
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

    fn at(&self, slot: u16) -> Track<'_> {
        let entry = &self.entries[usize::from(slot)];
        let artist = fallback(self.resolve(entry.artist), UNKNOWN_ARTIST);
        Track {
            id: entry.id,
            title: fallback(self.resolve(entry.title), UNKNOWN_TRACK),
            artist,
            album: Album {
                title: fallback(self.resolve(entry.album), UNKNOWN_ALBUM),
                artist: fallback(self.resolve(entry.album_artist), artist),
            },
            disc: (entry.disc != 0).then_some(entry.disc),
            track: (entry.track != 0).then_some(entry.track),
        }
    }

    fn resolve(&self, text: Text) -> &str {
        let start = usize::from(text.0);
        if start == 0 {
            return "";
        }
        let len = u16::from_le_bytes([self.text[start - 2], self.text[start - 1]]);
        core::str::from_utf8(&self.text[start..start + usize::from(len)]).unwrap()
    }
}

impl<const TRACKS: usize, const TEXT_BYTES: usize> Default for Index<TRACKS, TEXT_BYTES> {
    fn default() -> Self {
        Self::new()
    }
}

fn fallback<'a>(value: &'a str, missing: &'a str) -> &'a str {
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

fn name_order(a: &str, b: &str) -> Ordering {
    a.bytes()
        .map(|byte| byte.to_ascii_lowercase())
        .cmp(b.bytes().map(|byte| byte.to_ascii_lowercase()))
        .then_with(|| a.cmp(b))
}

fn title_order(a: Track<'_>, b: Track<'_>) -> Ordering {
    name_order(a.title, b.title).then_with(|| a.id.cmp(&b.id))
}

fn album_name_order(a: Album<'_>, b: Album<'_>) -> Ordering {
    name_order(a.title, b.title).then_with(|| name_order(a.artist, b.artist))
}

fn album_order(a: Track<'_>, b: Track<'_>) -> Ordering {
    album_name_order(a.album, b.album)
        .then_with(|| a.disc.unwrap_or(1).cmp(&b.disc.unwrap_or(1)))
        .then_with(|| {
            a.track
                .unwrap_or(u16::MAX)
                .cmp(&b.track.unwrap_or(u16::MAX))
        })
        .then_with(|| a.track.is_none().cmp(&b.track.is_none()))
        .then_with(|| title_order(a, b))
}
