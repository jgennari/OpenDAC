//! Metadata for the eight slots of one folder page. Labels use UTF-8 prefixes
//! up to 31 bytes. Longer group names use a suffix hash to distinguish prefixes.
use core::cmp::Ordering;
use echolab::{
    metadata::Tags,
    ui::{Directory, LibraryView},
};

const SLOTS: usize = 8;
const NONE: u8 = SLOTS as u8;
const LABEL_BYTES: usize = 31;

#[derive(Clone, Copy)]
struct Text {
    bytes: [u8; LABEL_BYTES],
    len: u8,
}

impl Text {
    const EMPTY: Self = Self {
        bytes: [0; LABEL_BYTES],
        len: 0,
    };

    fn set(&mut self, value: &str) -> usize {
        let mut end = value.len().min(LABEL_BYTES);
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        for (dst, &src) in self.bytes.iter_mut().zip(&value.as_bytes()[..end]) {
            *dst = src;
        }
        self.len = end as u8;
        end
    }

    fn bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

#[derive(Clone, Copy)]
struct Group {
    suffix: u32,
    label: Text,
}

impl Group {
    const EMPTY: Self = Self {
        suffix: 0,
        label: Text::EMPTY,
    };

    fn set(&mut self, value: &str) {
        let end = self.label.set(value);
        // Distinguish names with the same displayed prefix, within hash limits.
        self.suffix = if end == value.len() {
            0
        } else {
            let mut hash = 0x811c9dc5u32;
            for &byte in &value.as_bytes()[end..] {
                hash = (hash ^ u32::from(byte)).wrapping_mul(0x01000193);
            }
            hash.max(1)
        };
    }

    fn cmp(&self, other: &Self) -> Ordering {
        name_order(self.label.bytes(), other.label.bytes())
            .then_with(|| self.suffix.cmp(&other.suffix))
    }
}

#[derive(Clone, Copy)]
struct Entry {
    title: Text,
    artist: Group,
    album: Group,
    number: u32,
}

impl Entry {
    const EMPTY: Self = Self {
        title: Text::EMPTY,
        artist: Group::EMPTY,
        album: Group::EMPTY,
        number: 0,
    };

    fn album_order(&self, other: &Self) -> Ordering {
        self.album
            .cmp(&other.album)
            .then_with(|| self.artist.cmp(&other.artist))
    }
}

pub struct Compact {
    entries: [Entry; SLOTS],
    rows: [u8; SLOTS],
    count: u8,
    present: u8,
    view: LibraryView,
    artist: u8,
    album: u8,
}

impl Compact {
    pub const EMPTY: Self = Self {
        entries: [Entry::EMPTY; SLOTS],
        rows: [0; SLOTS],
        count: 0,
        present: 0,
        view: LibraryView::Folders,
        artist: NONE,
        album: NONE,
    };

    /// Drop the page entries and return to the current view's root.
    pub fn clear(&mut self) {
        self.present = 0;
        self.open(self.view);
    }

    /// Use the original page slot, including any folder slots before it.
    /// Replacing a slot or adding a track can change visible row positions.
    pub fn insert(&mut self, slot: usize, tags: Tags<'_>, filename: &str) {
        let Some(entry) = self.entries.get_mut(slot) else {
            return;
        };
        entry
            .title
            .set(fallback(tags.title, fallback(filename, "Unknown Track")));
        entry.artist.set(fallback(
            tags.album_artist,
            fallback(tags.artist, "Unknown Artist"),
        ));
        entry.album.set(fallback(tags.album, "Unknown Album"));
        let disc = tags.disc.unwrap_or(1).max(1);
        let track = tags.track.unwrap_or(0).wrapping_sub(1);
        entry.number = (u32::from(disc) << 16) | u32::from(track);
        self.present |= 1 << slot;
        self.rebuild();
    }

    pub fn open(&mut self, view: LibraryView) {
        self.view = view;
        self.artist = NONE;
        self.album = NONE;
        self.rebuild();
    }

    pub fn enter(&mut self, index: usize) {
        let Some(slot) = self.row(index) else {
            return;
        };
        if self.artists() {
            self.artist = slot;
        } else if self.groups() {
            self.album = slot;
        } else {
            return;
        }
        self.rebuild();
    }

    pub fn up(&mut self) -> Option<usize> {
        let slot = if self.album != NONE {
            core::mem::replace(&mut self.album, NONE)
        } else if self.artist != NONE {
            core::mem::replace(&mut self.artist, NONE)
        } else {
            return None;
        };
        self.rebuild();
        self.rows[..usize::from(self.count)]
            .iter()
            .position(|&row| self.compare(row, slot).is_eq())
    }

    pub fn directory(&self) -> Directory {
        let count = u16::from(self.count);
        let (folders, tracks) = if self.groups() {
            (count, 0)
        } else {
            (0, count)
        };
        Directory::Loaded { folders, tracks }
    }

    pub fn nested(&self) -> bool {
        self.artist != NONE || self.album != NONE
    }

    pub fn title(&self, index: usize) -> &str {
        let Some(slot) = self.row(index) else {
            return "";
        };
        let entry = &self.entries[usize::from(slot)];
        let bytes = if self.artists() {
            entry.artist.label.bytes()
        } else if self.groups() {
            entry.album.label.bytes()
        } else {
            entry.title.bytes()
        };
        core::str::from_utf8(bytes).unwrap_or("")
    }

    pub fn track(&self, index: usize) -> Option<usize> {
        if self.groups() {
            return None;
        }
        self.row(index).map(usize::from)
    }

    fn row(&self, index: usize) -> Option<u8> {
        self.rows[..usize::from(self.count)].get(index).copied()
    }

    fn artists(&self) -> bool {
        self.view == LibraryView::Artists && self.artist == NONE
    }

    fn groups(&self) -> bool {
        self.album == NONE && matches!(self.view, LibraryView::Artists | LibraryView::Albums)
    }

    fn compare(&self, a: u8, b: u8) -> Ordering {
        let a = &self.entries[usize::from(a)];
        let b = &self.entries[usize::from(b)];
        if self.artists() {
            a.artist.cmp(&b.artist)
        } else if self.groups() {
            a.album_order(b)
        } else {
            let numbers = if self.album != NONE {
                a.number.cmp(&b.number)
            } else {
                Ordering::Equal
            };
            numbers.then_with(|| name_order(a.title.bytes(), b.title.bytes()))
        }
    }

    fn rebuild(&mut self) {
        self.count = 0;
        if self.view == LibraryView::Folders {
            return;
        }
        let groups = self.groups();
        'slots: for slot in 0..SLOTS as u8 {
            let entry = &self.entries[usize::from(slot)];
            if self.present & (1 << slot) == 0
                || (self.artist != NONE
                    && !entry
                        .artist
                        .cmp(&self.entries[usize::from(self.artist)].artist)
                        .is_eq())
                || (self.album != NONE
                    && !entry
                        .album_order(&self.entries[usize::from(self.album)])
                        .is_eq())
            {
                continue;
            }

            let count = usize::from(self.count);
            let mut pos = 0;
            while pos < count {
                match self.compare(self.rows[pos], slot) {
                    Ordering::Greater => break,
                    Ordering::Equal if groups => continue 'slots,
                    _ => pos += 1,
                }
            }
            for i in (pos..count).rev() {
                self.rows[i + 1] = self.rows[i];
            }
            self.rows[pos] = slot;
            self.count += 1;
        }
    }
}

fn name_order(a: &[u8], b: &[u8]) -> Ordering {
    let mut exact = Ordering::Equal;
    for (&a, &b) in a.iter().zip(b) {
        if a != b {
            let folded = a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase());
            if !folded.is_eq() {
                return folded;
            }
            if exact.is_eq() {
                exact = a.cmp(&b);
            }
        }
    }
    a.len().cmp(&b.len()).then(exact)
}

fn fallback<'a>(value: &'a str, missing: &'a str) -> &'a str {
    if value.is_empty() { missing } else { value }
}

const _: () = assert!(core::mem::size_of::<Compact>() < 900);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn groups_keep_slots_and_disc_order() {
        let mut index = Compact::EMPTY;
        for (slot, artist, disc, track) in [
            (4, "B", 1, 1),
            (6, "A", 2, 1),
            (3, "A", 1, 2),
            (7, "A", 1, 1),
        ] {
            index.insert(
                slot,
                Tags {
                    title: "Duplicate",
                    artist,
                    album: "Same",
                    disc: Some(disc),
                    track: Some(track),
                    ..Tags::default()
                },
                "x",
            );
        }
        index.open(LibraryView::Artists);
        assert_eq!(index.title(0), "A");
        index.enter(0);
        assert_eq!(index.title(0), "Same");
        index.enter(0);
        assert_eq!(
            [0, 1, 2, 3].map(|i| index.track(i)),
            [Some(7), Some(3), Some(6), None]
        );
        assert_eq!(index.up(), Some(0));
        assert_eq!(index.up(), Some(0));
        index.open(LibraryView::Albums);
        assert_eq!(
            index.directory(),
            Directory::Loaded {
                folders: 2,
                tracks: 0
            }
        );
        index.clear();
        index.insert(1, Tags::default(), "File.wav");
        index.open(LibraryView::AllTracks);
        assert_eq!(index.title(0), "File.wav");
        assert_eq!(index.track(0), Some(1));
    }
}
