//! Bounded card-wide metadata and the sorted rows for the current view.
use core::cmp::Ordering;
use echolab::{
    metadata::Tags,
    ui::{Directory, LibraryView},
};

use crate::fat::{Entry, FileKey};

const SLOTS: usize = 32;
const NONE: u8 = 0;
const TEXT_BYTES: usize = 1024;

#[derive(Clone, Copy)]
struct Record {
    file: FileKey,
    title: u16,
    artist: u16,
    album: u16,
    number: u32,
}

impl Record {
    const EMPTY: Self = Self {
        file: FileKey::EMPTY,
        title: 0,
        artist: 0,
        album: 0,
        number: 0,
    };
}

/// A metadata list selection within one mounted catalog.
#[derive(Clone, Copy)]
pub struct CatalogView {
    view: LibraryView,
    artist: u8,
    album: u8,
}

pub struct Compact {
    entries: [Record; SLOTS],
    text: [u8; TEXT_BYTES],
    used: u16,
    len: u8,
    rows: [u8; SLOTS],
    count: u8,
    view: LibraryView,
    artist: u8,
    album: u8,
}

impl Compact {
    pub const EMPTY: Self = Self {
        entries: [Record::EMPTY; SLOTS],
        text: [0; TEXT_BYTES],
        used: 0,
        len: 0,
        rows: [0; SLOTS],
        count: 0,
        view: LibraryView::Folders,
        artist: NONE,
        album: NONE,
    };

    pub fn clear(&mut self) {
        self.len = 0;
        self.used = 0;
        self.open(LibraryView::Folders);
    }

    fn label(&self, offset: u16) -> &[u8] {
        let offset = usize::from(offset);
        &self.text[offset + 1..][..usize::from(self.text[offset])]
    }

    fn intern(&mut self, label: &str) -> Option<u16> {
        let label = label.as_bytes();
        let mut pos = 0;
        while pos < self.used {
            let stored = self.label(pos);
            if stored == label {
                return Some(pos);
            }
            pos += 1 + stored.len() as u16;
        }
        let end = usize::from(pos) + 1 + label.len();
        if end > TEXT_BYTES {
            return None;
        }
        self.text[usize::from(pos)] = label.len() as u8;
        self.text[usize::from(pos) + 1..end].copy_from_slice(label);
        self.used = end as u16;
        Some(pos)
    }

    pub(super) fn insert(&mut self, file: FileKey, tags: Tags<'_>, filename: &str) -> bool {
        let slot = usize::from(self.len);
        if slot == SLOTS {
            return false;
        }
        let saved = self.used;
        let title = fallback(tags.title, fallback(filename, "Unknown Track"));
        let artist = fallback(tags.album_artist, fallback(tags.artist, "Unknown Artist"));
        let album = fallback(tags.album, "Unknown Album");
        let (Some(title), Some(artist), Some(album)) =
            (self.intern(title), self.intern(artist), self.intern(album))
        else {
            self.used = saved;
            return false;
        };
        let disc = tags.disc.unwrap_or(1).max(1);
        let track = tags.track.unwrap_or(0).wrapping_sub(1);
        self.entries[slot] = Record {
            file,
            title,
            artist,
            album,
            number: (u32::from(disc) << 16) | u32::from(track),
        };
        self.len += 1;
        self.rebuild();
        true
    }

    pub fn entry(&self, index: usize) -> Option<Entry> {
        let slot = self.track(index)?;
        Some(self.entries[slot].file.entry())
    }

    /// Resolve a stable track slot independently of the current list.
    pub fn entry_for_slot(&self, slot: u8) -> Option<Entry> {
        (slot != 0 && slot <= self.len).then(|| self.record(slot).file.entry())
    }

    pub fn title_for_slot(&self, slot: u8) -> &str {
        if slot == 0 || slot > self.len {
            return "";
        }
        core::str::from_utf8(self.label(self.record(slot).title)).unwrap_or("")
    }

    pub fn selection(&self, index: usize) -> Option<u8> {
        self.row(index)
    }

    pub fn position(&self, slot: u8) -> Option<usize> {
        self.rows[..usize::from(self.count)]
            .iter()
            .position(|&row| row == slot)
    }

    pub fn list(&self) -> u32 {
        let view = self.view as u32;
        0x8000_0000 | view | (u32::from(self.artist) << 8) | (u32::from(self.album) << 16)
    }

    pub fn open(&mut self, view: LibraryView) {
        self.view = view;
        self.artist = NONE;
        self.album = NONE;
        self.rebuild();
    }

    pub fn view_state(&self) -> CatalogView {
        CatalogView {
            view: self.view,
            artist: self.artist,
            album: self.album,
        }
    }

    /// Restore a view captured on the current mount.
    pub fn restore_view(&mut self, view: CatalogView) {
        self.view = view.view;
        self.artist = if view.artist <= self.len {
            view.artist
        } else {
            NONE
        };
        self.album = if view.album <= self.len {
            view.album
        } else {
            NONE
        };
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
        let entry = self.record(slot);
        let bytes = if self.artists() {
            self.label(entry.artist)
        } else if self.groups() {
            self.label(entry.album)
        } else {
            self.label(entry.title)
        };
        core::str::from_utf8(bytes).unwrap_or("")
    }

    pub fn track(&self, index: usize) -> Option<usize> {
        if self.groups() {
            return None;
        }
        self.row(index).map(|row| usize::from(row - 1))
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
        let a = self.record(a);
        let b = self.record(b);
        if self.artists() {
            self.order(a.artist, b.artist)
        } else if self.groups() {
            self.order(a.album, b.album)
                .then_with(|| self.order(a.artist, b.artist))
        } else {
            let numbers = if self.album != NONE {
                a.number.cmp(&b.number)
            } else {
                Ordering::Equal
            };
            numbers.then_with(|| self.order(a.title, b.title))
        }
    }

    fn record(&self, row: u8) -> &Record {
        &self.entries[usize::from(row - 1)]
    }

    fn order(&self, a: u16, b: u16) -> Ordering {
        name_order(self.label(a), self.label(b))
    }

    fn rebuild(&mut self) {
        self.count = 0;
        if self.view == LibraryView::Folders {
            return;
        }
        let groups = self.groups();
        'slots: for slot in 1..=self.len {
            let entry = self.record(slot);
            if (self.artist != NONE && entry.artist != self.record(self.artist).artist)
                || (self.album != NONE && {
                    let album = self.record(self.album);
                    entry.album != album.album || entry.artist != album.artist
                })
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

const _: () = assert!(core::mem::size_of::<Compact>() <= 1712);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn groups_keep_slots_and_disc_order() {
        let mut index = Compact::EMPTY;
        for (artist, disc, track) in [("B", 1, 1), ("A", 2, 1), ("A", 1, 2), ("A", 1, 1)] {
            index.insert(
                FileKey::EMPTY,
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
            [Some(3), Some(2), Some(1), None]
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
        index.insert(FileKey::EMPTY, Tags::default(), "File.wav");
        index.open(LibraryView::AllTracks);
        assert_eq!(index.title(0), "File.wav");
        assert_eq!(index.track(0), Some(0));
    }
    #[test]
    fn capacity_keeps_published_rows_and_stable_track_identity() {
        let mut index = Compact::EMPTY;
        index.open(LibraryView::AllTracks);
        assert!(index.insert(Entry::from_file(9, 100).file_key(), Tags::default(), "Z"));
        let selected = index.selection(0).unwrap();
        for cluster in 10..41 {
            assert!(index.insert(
                Entry::from_file(cluster, 200).file_key(),
                Tags::default(),
                "A",
            ));
        }
        assert_eq!(index.position(selected), Some(31));
        assert!(!index.insert(FileKey::EMPTY, Tags::default(), "Overflow"));
        assert_eq!(index.position(selected), Some(31));
        let entry = index.entry(31).unwrap();
        assert_eq!((entry.first_cluster(), entry.size), (9, 100));
    }

    #[test]
    fn exhausted_text_rolls_back_an_incomplete_record() {
        let mut index = Compact::EMPTY;
        for i in 0..7 {
            let bytes = [b'a' + i; 128];
            let title = core::str::from_utf8(&bytes).unwrap();
            assert!(index.insert(FileKey::EMPTY, Tags::default(), title));
        }
        let used = index.used;
        let bytes = [b'z'; 128];
        let album = core::str::from_utf8(&bytes).unwrap();
        let tags = Tags {
            album,
            ..Tags::default()
        };
        assert!(!index.insert(FileKey::EMPTY, tags, "New"));
        assert_eq!(index.used, used);
        assert_eq!(index.len, 7);
        assert!(index.insert(FileKey::EMPTY, Tags::default(), "New"));
    }
}
