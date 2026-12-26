//! Bounded card-wide metadata and the sorted rows for the current view.
use core::cmp::Ordering;
use opendac::{
    metadata::Tags,
    ui::{Directory, LibraryView},
};

use crate::fat::{Entry, FileKey};

const SLOTS: usize = 32;
const PINNED: usize = SLOTS;
const NONE: u8 = 0;
const TEXT_BYTES: usize = 1024;
const LABEL_HEADER: u16 = 2;
const DUPLICATE: u8 = 1;
const SAME_FILE: u8 = 2;
const SAME_FOLDER: u8 = 4;
const SAME_TOP: u8 = 8;
pub(super) const HINT_BYTES: usize = 16;
pub(super) type AliasStem = [u8; 8];

#[derive(Clone, Copy)]
pub(super) struct HintNames {
    pub filename: AliasStem,
    pub folder: AliasStem,
    pub top_folder: AliasStem,
}

impl HintNames {
    #[cfg(test)]
    pub const EMPTY: Self = Self {
        filename: [0; 8],
        folder: [0; 8],
        top_folder: [0; 8],
    };

    #[inline(never)]
    fn conflicts(&self, other: &Self) -> u8 {
        DUPLICATE
            | (if self.filename == other.filename {
                SAME_FILE
            } else {
                0
            })
            | (if self.folder == other.folder || self.folder == other.top_folder {
                SAME_FOLDER
            } else {
                0
            })
            | (if self.top_folder == other.top_folder || self.top_folder == other.folder {
                SAME_TOP
            } else {
                0
            })
    }
}

#[inline(never)]
pub(super) fn alias_stem(name: crate::fat::ShortName) -> AliasStem {
    let mut stem = [0; 8];
    let chars = name.as_bytes()[..8]
        .iter()
        .copied()
        .filter(|b| matches!(b, b'A'..=b'Z' | b'0'..=b'9' | b'&' | b'-'));
    for (dst, src) in stem.iter_mut().zip(chars) {
        *dst = src;
    }
    stem
}

#[derive(Clone, Copy)]
struct Record {
    file: FileKey,
    title: u16,
    artist: u16,
    album: u16,
    performer: u16,
    conflicts: u8,
    number: u32,
}

impl Record {
    // Slots beyond len are overwritten in full before use. Keep them zero
    // so the player can clear the index without a full-size RX template.
    // Live group records still need EMPTY's missing-performer sentinel.
    const UNUSED: Self = Self {
        performer: 0,
        ..Self::EMPTY
    };

    const EMPTY: Self = Self {
        file: FileKey::EMPTY,
        title: 0,
        artist: 0,
        album: 0,
        performer: u16::MAX,
        conflicts: 0,
        number: 0,
    };
}

/// A metadata list selection within one mounted catalog.
#[derive(Clone, Copy)]
pub struct CatalogView {
    pub(super) view: LibraryView,
    artist: u8,
    album: u8,
}

#[derive(Clone, Copy, Default)]
pub(super) struct GroupCutoff {
    pub(super) album: u16,
    pub(super) end: u16,
}

pub struct Compact {
    // Copy on first eviction only. Queue's slot order remains immutable even
    // when another page reuses every record and string offset.
    pinned: u8,
    files: [FileKey; PINNED],
    titles: [[u8; 16]; PINNED],
    secondary: [[u8; 16]; PINNED],
    entries: [Record; SLOTS],
    // Track hints and the group traversal key belong to different views.
    names: [[[u8; 8]; 3]; PINNED],
    text: [u8; TEXT_BYTES],
    used: u16,
    len: u8,
    rows: [u8; SLOTS],
    count: u8,
    view: LibraryView,
    artist: u8,
    album: u8,
}

// Only complete, independently rebuildable metadata windows are cached.
// The pinned playback table always stays with the live Compact.
#[derive(Clone, Copy)]
pub(super) struct Snapshot {
    records: [Record; SLOTS],
    text: [u8; 800],
    used: u16,
    len: u8,
}

impl Snapshot {
    pub(super) const EMPTY: Self = Self {
        records: [Record::UNUSED; SLOTS],
        text: [0; 800],
        used: 0,
        len: 0,
    };
}
impl Compact {
    pub(super) fn cacheable(&self, grouped: bool) -> bool {
        !(self.used > 800
            || self.len == 0
            || !grouped
                && self.entries[..self.len as usize]
                    .iter()
                    .any(|r| r.conflicts != 0 || r.performer == u16::MAX))
    }
    pub(super) fn snapshot(&self, dst: &mut Snapshot) {
        dst.records = self.entries;
        dst.text.copy_from_slice(&self.text[..800]);
        dst.used = self.used;
        dst.len = self.len;
    }
    pub(super) fn recover(&mut self, saved: &Snapshot, service: &mut dyn FnMut()) {
        self.entries = saved.records;
        self.text[..800].copy_from_slice(&saved.text);
        self.used = saved.used;
        self.len = saved.len;
        self.rebuild(service);
    }
}
impl Compact {
    pub const EMPTY: Self = Self {
        pinned: 0,
        files: [FileKey::EMPTY; PINNED],
        titles: [[0; 16]; PINNED],
        secondary: [[0; 16]; PINNED],
        entries: [Record::UNUSED; SLOTS],
        names: [[[0; 8]; 3]; PINNED],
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
        self.pinned = 0;
        self.open(LibraryView::Folders);
    }

    pub(super) fn rows(&self) -> i32 {
        i32::from(self.count)
    }

    pub(super) fn next_page(&mut self) {
        self.len = 0;
        self.used = 0;
        self.count = 0;
    }

    pub(super) fn groups(&self) -> bool {
        self.album == NONE && matches!(self.view, LibraryView::Artists | LibraryView::Albums)
    }

    pub(super) fn representative(&self, row: usize) -> Option<u32> {
        Some(self.record(self.row(row)?).file.entry().first_cluster())
    }

    pub(super) fn group_key(&self, row: u8) -> (&[u8], &[u8]) {
        let record = self.record(row);
        (
            self.label(record.album),
            if self.artists() {
                &[]
            } else {
                self.label(record.artist)
            },
        )
    }

    pub(super) fn matches_track_group(&self, (album, artist): (&[u8], &[u8])) -> bool {
        self.group_key(1) == (album, artist)
    }

    pub(super) fn set_group_cutoff(&mut self, cutoff: &mut GroupCutoff, key: (&[u8], &[u8])) {
        Self::write_cutoff(&mut self.names, cutoff, key);
    }

    pub(super) fn advance_group_cutoff(&mut self, cutoff: &mut GroupCutoff) {
        let record = self.record(self.rows[usize::from(self.count - 1)]);
        let album = record.album;
        let artist = record.artist;
        let key = (
            Self::text_label(&self.text, album),
            if self.artists() {
                &[]
            } else {
                Self::text_label(&self.text, artist)
            },
        );
        Self::write_cutoff(&mut self.names, cutoff, key);
    }

    fn write_cutoff(
        names: &mut [[[u8; 8]; 3]; PINNED],
        cutoff: &mut GroupCutoff,
        (album, artist): (&[u8], &[u8]),
    ) {
        let end = album.len() + artist.len();
        let key = names.as_flattened_mut().as_flattened_mut();
        key[..album.len()].copy_from_slice(album);
        key[album.len()..end].copy_from_slice(artist);
        cutoff.album = album.len() as u16;
        cutoff.end = end as u16;
    }

    pub(super) fn group_cutoff(&self, cutoff: GroupCutoff) -> (&[u8], &[u8]) {
        let key = self.names.as_flattened().as_flattened();
        let album = usize::from(cutoff.album);
        (&key[..album], &key[album..usize::from(cutoff.end)])
    }

    /// Catalog rows are already unique and in group_order. Copy only the
    /// visible page, with no duplicate search or insertion sort.
    #[cfg(feature = "player")]
    pub(super) fn append_group(&mut self, file: FileKey, key: (&[u8], &[u8])) -> bool {
        if self.len == SLOTS as u8 {
            return false;
        }
        let saved = self.used;
        let Some(album) = self.append_bytes(key.0) else {
            return false;
        };
        let artist = if self.artists() {
            album
        } else if let Some(offset) = self.append_bytes(key.1) {
            offset
        } else {
            self.used = saved;
            return false;
        };
        self.entries[usize::from(self.len)] = Record {
            file,
            album,
            artist,
            title: album,
            ..Record::EMPTY
        };
        self.len += 1;
        self.rows[usize::from(self.count)] = self.len;
        self.count += 1;
        true
    }

    pub(super) fn insert_group(
        &mut self,
        file: FileKey,
        key: (&[u8], &[u8]),
        overflow: &mut bool,
        service: &mut dyn FnMut(),
    ) {
        for &row in &self.rows[..usize::from(self.count)] {
            service();
            if self.group_key(row) == key {
                return;
            }
        }
        loop {
            let last = (self.count != 0)
                .then(|| group_order(key, self.group_key(self.rows[usize::from(self.count - 1)])));
            if !(*overflow && last.is_some_and(Ordering::is_gt)) {
                let saved = self.used;
                if self.len < SLOTS as u8
                    && let Some(album) = self.intern_bytes(key.0, service)
                    && let Some(artist) =
                        self.intern_bytes(if self.artists() { key.0 } else { key.1 }, service)
                {
                    self.entries[usize::from(self.len)] = Record {
                        file,
                        album,
                        artist,
                        title: album,
                        ..Record::EMPTY
                    };
                    self.len += 1;
                    self.add_row(self.len, service);
                    return;
                }
                self.used = saved;
            }
            *overflow = true;
            // Once a key is omitted, the greatest retained key can only
            // decrease. Every omitted key remains beyond the page boundary.
            if last != Some(Ordering::Less) {
                return;
            }
            self.remove_last_group(service);
        }
    }

    fn remove_last_group(&mut self, service: &mut dyn FnMut()) {
        self.count -= 1;
        let slot = self.rows[usize::from(self.count)];
        let removed = *self.record(slot);
        self.entries[usize::from(slot - 1)] = *self.record(self.len);
        for row in &mut self.rows[..usize::from(self.count)] {
            if *row == self.len {
                *row = slot;
            }
        }
        self.len -= 1;

        // Delete the unused strings from high offset to low. The lower
        // offset stays valid even if the higher string was reclaimed.
        self.reclaim_group_label(removed.album.max(removed.artist), service);
        if removed.album != removed.artist {
            self.reclaim_group_label(removed.album.min(removed.artist), service);
        }
    }

    fn reclaim_group_label(&mut self, offset: u16, service: &mut dyn FnMut()) {
        let records = &mut self.entries[..usize::from(self.len)];
        for record in records.iter() {
            service();
            if record.album == offset || record.artist == offset {
                return;
            }
        }
        let n = self.label(offset).len() as u16 + LABEL_HEADER;
        self.text.copy_within(
            usize::from(offset + n)..usize::from(self.used),
            usize::from(offset),
        );
        self.used -= n;
        for record in &mut self.entries[..usize::from(self.len)] {
            service();
            for field in [&mut record.artist, &mut record.album, &mut record.title] {
                if *field > offset {
                    *field -= n;
                }
            }
        }
    }

    pub(super) fn set_depth(&mut self, depth: usize) {
        self.artist = u8::from(depth >= 1 && self.view == LibraryView::Artists);
        self.album = u8::from(depth >= 2);
    }

    fn label(&self, offset: u16) -> &[u8] {
        Self::text_label(&self.text, offset)
    }

    fn text_label(text: &[u8], offset: u16) -> &[u8] {
        let offset = usize::from(offset);
        let mut len = usize::from(text[offset]);
        len |= usize::from(text[offset + 1]) << 8;
        &text[offset + usize::from(LABEL_HEADER)..][..len]
    }

    fn intern_bytes(&mut self, label: &[u8], service: &mut dyn FnMut()) -> Option<u16> {
        let mut pos = 0;
        while pos < self.used {
            service();
            let stored = self.label(pos);
            if stored == label {
                return Some(pos);
            }
            pos += LABEL_HEADER + stored.len() as u16;
        }
        self.append_bytes(label)
    }

    fn append_bytes(&mut self, label: &[u8]) -> Option<u16> {
        let pos = self.used;
        let start = usize::from(pos + LABEL_HEADER);
        let end = start + label.len();
        if end > TEXT_BYTES {
            return None;
        }
        self.text[usize::from(pos)] = label.len() as u8;
        self.text[usize::from(pos) + 1] = (label.len() >> 8) as u8;
        self.text[start..end].copy_from_slice(label);
        self.used = end as u16;
        Some(pos)
    }

    #[cfg(test)]
    fn insert(&mut self, file: FileKey, tags: Tags<'_>, filename: &str) -> bool {
        self.insert_serviced(file, tags, filename, HintNames::EMPTY, &mut || {})
    }

    pub(super) fn insert_serviced(
        &mut self,
        file: FileKey,
        tags: Tags<'_>,
        filename: &str,
        names: HintNames,
        service: &mut dyn FnMut(),
    ) -> bool {
        let slot = usize::from(self.len);
        if slot == SLOTS {
            return false;
        }
        let saved = self.used;
        let title = if opendac::ui::readable_music_label(tags.title)
            || !opendac::ui::readable_music_label(filename)
        {
            fallback(tags.title, fallback(filename, "Unknown Track"))
        } else {
            filename
        };
        let artist = fallback(tags.album_artist, fallback(tags.artist, "Unknown Artist"));
        let album = fallback(tags.album, "Unknown Album");
        let (Some(title), Some(artist), Some(album)) = (
            self.intern_bytes(&title.as_bytes()[..title.floor_char_boundary(255)], service),
            self.intern_bytes(artist.as_bytes(), service),
            self.intern_bytes(album.as_bytes(), service),
        ) else {
            self.used = saved;
            return false;
        };
        let disc = tags.disc.unwrap_or(1).max(1);
        let track = tags.track.unwrap_or(0).wrapping_sub(1);
        let mut conflicts = 0;
        let mut performer = u16::MAX;
        let name = fallback(tags.artist, tags.album_artist);
        if !name.is_empty() {
            performer = artist;
            if !tags.album_artist.is_empty() && name != tags.album_artist {
                performer = self
                    .intern_bytes(name.as_bytes(), service)
                    .unwrap_or(artist);
            }
        }
        for other in 0..slot {
            service();
            let previous = self.entries[other].title;
            if title == previous
                || opendac::ui::same_music_label(
                    core::str::from_utf8(self.label(title)).unwrap_or(""),
                    core::str::from_utf8(self.label(previous)).unwrap_or(""),
                )
            {
                conflicts |= names.conflicts(&self.hint_names(other));
                self.entries[other].conflicts |= self.hint_names(other).conflicts(&names);
            }
        }
        self.names[slot] = [names.filename, names.folder, names.top_folder];
        self.entries[slot] = Record {
            file,
            title,
            artist,
            album,
            performer,
            conflicts,
            number: (u32::from(disc) << 16) | u32::from(track),
        };
        self.len += 1;
        self.add_row(self.len, service);
        true
    }

    pub fn entry(&self, index: usize) -> Option<Entry> {
        let slot = self.track(index)?;
        Some(self.entries[slot].file.entry())
    }

    pub(super) fn unpin(&mut self) {
        self.pinned = 0;
    }

    pub(super) fn pin(&mut self, service: &mut dyn FnMut()) {
        if self.pinned == 0 {
            for i in 0..usize::from(self.len) {
                service();
                self.files[i] = self.entries[i].file;
                let mut buf = [0; 261];
                let title = self.caption(i as u8 + 1, &mut buf);
                let n = title.floor_char_boundary(15);
                let mut saved = [0; 16];
                saved[0] = n as u8;
                saved[1..1 + n].copy_from_slice(&title.as_bytes()[..n]);
                self.titles[i] = saved;
                let secondary = self.secondary_for_slot(i as u8 + 1);
                let n = secondary.floor_char_boundary(15);
                saved[0] = n as u8;
                saved[1..1 + n].copy_from_slice(&secondary.as_bytes()[..n]);
                self.secondary[i] = saved;
            }
            self.pinned = self.len;
        }
    }

    /// Resolve a stable track slot independently of the current list.
    pub fn entry_for_slot(&self, slot: u8) -> Option<Entry> {
        if self.pinned != 0 {
            return (slot != 0 && slot <= self.pinned)
                .then(|| self.files[usize::from(slot - 1)].entry());
        }
        (slot != 0 && slot <= self.len).then(|| self.record(slot).file.entry())
    }

    /// Prefix the tag number on screen only. Keep the interned title
    /// independent of track order and duplicate-title matching.
    pub fn caption<'a>(&'a self, slot: u8, buf: &'a mut [u8; 261]) -> &'a str {
        let title = self.title_for_slot(slot);
        if self.pinned != 0 || title.is_empty() {
            return title;
        }
        let start = prefix(self.record(slot).number, buf);
        if start == 6 {
            return title;
        }
        buf[6..6 + title.len()].copy_from_slice(title.as_bytes());
        core::str::from_utf8(&buf[start..6 + title.len()]).unwrap_or(title)
    }

    pub(super) fn row_number(&self, index: usize) -> u32 {
        self.track(index)
            .map_or(u32::MAX, |i| self.entries[i].number)
    }

    pub fn title_for_slot(&self, slot: u8) -> &str {
        if self.pinned != 0 && slot != 0 && slot <= self.pinned {
            let title = &self.titles[usize::from(slot - 1)];
            return core::str::from_utf8(&title[1..][..usize::from(title[0])]).unwrap_or("");
        }
        if self.pinned != 0 || slot == 0 || slot > self.len {
            return "";
        }
        core::str::from_utf8(self.label(self.record(slot).title)).unwrap_or("")
    }

    pub fn secondary_for_slot(&self, slot: u8) -> &str {
        if self.pinned != 0 {
            return if slot != 0 && slot <= self.pinned {
                let label = &self.secondary[usize::from(slot - 1)];
                core::str::from_utf8(&label[1..][..usize::from(label[0])]).unwrap_or("")
            } else {
                ""
            };
        }
        if slot == 0 || slot > self.len {
            return "";
        }
        let record = self.record(slot);
        let bytes = if record.performer != u16::MAX {
            self.label(record.performer)
        } else {
            &self.names[usize::from(slot - 1)][1]
        };
        core::str::from_utf8(bytes)
            .unwrap_or("")
            .trim_end_matches('\0')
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
        self.open_serviced(view, &mut || {})
    }

    pub(super) fn open_serviced(&mut self, view: LibraryView, service: &mut dyn FnMut()) {
        self.view = view;
        self.artist = NONE;
        self.album = NONE;
        self.rebuild(service);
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
        self.rebuild(&mut || {});
    }

    pub fn enter(&mut self, index: usize) {
        self.enter_serviced(index, &mut || {})
    }

    pub(super) fn enter_serviced(&mut self, index: usize, service: &mut dyn FnMut()) {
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
        self.rebuild(service);
    }

    pub fn up(&mut self) -> Option<usize> {
        self.up_serviced(&mut || {})
    }

    pub(super) fn up_serviced(&mut self, service: &mut dyn FnMut()) -> Option<usize> {
        let slot = if self.album != NONE {
            core::mem::replace(&mut self.album, NONE)
        } else if self.artist != NONE {
            core::mem::replace(&mut self.artist, NONE)
        } else {
            return None;
        };
        self.rebuild(service);
        // Groups retain the first matching slot as new records append.
        self.position(slot)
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

    pub(super) fn parent(&self) -> &str {
        if self.len == 0 {
            return "";
        }
        let bytes = if self.album != NONE {
            self.label(self.record(self.album).album)
        } else if self.artist != NONE {
            self.label(self.record(self.artist).artist)
        } else {
            return match self.view {
                LibraryView::Artists => "Artists",
                LibraryView::Albums => "Albums",
                _ => "Files",
            };
        };
        core::str::from_utf8(bytes).unwrap_or("")
    }

    pub(super) fn row_kind(&self) -> opendac::ui::MusicRow {
        use opendac::ui::MusicRow;
        if self.artists() {
            MusicRow::Artist
        } else if self.groups() {
            MusicRow::Album
        } else {
            MusicRow::Track
        }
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

    pub(super) fn hint(&self, index: usize, out: &mut [u8; HINT_BYTES]) -> usize {
        if self.groups() {
            return 0;
        }
        let Some(slot) = self.row(index) else {
            return 0;
        };
        let flags = self.record(slot).conflicts;
        if flags == 0 {
            return 0;
        }

        let names = self.hint_names(usize::from(slot - 1));
        let use_folder = flags & SAME_FILE != 0 || names.filename[0] == 0;
        let same_folder = flags & SAME_FOLDER != 0;
        let same_top = flags & SAME_TOP != 0;
        let stem = if !use_folder {
            &names.filename
        } else if same_folder && !same_top {
            &names.top_folder
        } else {
            &names.folder
        };
        let mut len = 0;
        if use_folder {
            if same_folder && same_top || stem[0] == 0 {
                // Slot numbers distinguish aliases that look the same or
                // have no supported characters.
                out[..4].copy_from_slice(&[b'#', b'0' + slot / 10, b'0' + slot % 10, b' ']);
                len = 4;
            }
            if stem[0] == 0 {
                return 3;
            }
            out[len..len + 4].copy_from_slice(b"DIR ");
            len += 4;
        }
        let stem_len = stem.iter().position(|&b| b == 0).unwrap_or(stem.len());
        out[len..len + stem_len].copy_from_slice(&stem[..stem_len]);
        len + stem_len
    }

    fn hint_names(&self, slot: usize) -> HintNames {
        let [filename, folder, top_folder] = self.names[slot];
        HintNames {
            filename,
            folder,
            top_folder,
        }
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
        // Equal labels share an interned offset. Avoid scanning long duplicate
        // names hundreds of times while the decoder is waiting for input to return.
        if a == b {
            return Ordering::Equal;
        }
        name_order(self.label(a), self.label(b))
    }

    fn rebuild(&mut self, service: &mut dyn FnMut()) {
        self.count = 0;
        for slot in 1..=self.len {
            self.add_row(slot, service);
        }
    }

    fn add_row(&mut self, slot: u8, service: &mut dyn FnMut()) {
        if self.view == LibraryView::Folders {
            return;
        }
        let groups = self.groups();

        service();
        let entry = self.record(slot);
        if (self.artist != NONE && entry.artist != self.record(self.artist).artist)
            || (self.album != NONE && {
                let album = self.record(self.album);
                entry.album != album.album || entry.artist != album.artist
            })
        {
            return;
        }

        let count = usize::from(self.count);
        let mut pos = 0;
        // Stable upper bound. Keep the longest foreground sort short enough
        // for the pending SD sector to be serviced during playback.
        let mut end = count;
        while pos < end {
            service();
            let mid = (pos + end) / 2;
            match self.compare(self.rows[mid], slot) {
                Ordering::Greater => end = mid,
                Ordering::Equal if groups => return,
                _ => pos = mid + 1,
            }
        }
        for i in (pos..count).rev() {
            self.rows[i + 1] = self.rows[i];
        }
        self.rows[pos] = slot;
        self.count += 1;
    }
}

#[inline(never)]
pub(super) fn prefix(number: u32, buf: &mut [u8]) -> usize {
    let mut n = (number as u16).wrapping_add(1);
    if n == 0 {
        return 6;
    }
    let mut start = 5;
    buf[5] = b' ';
    while n != 0 || start > 3 {
        start -= 1;
        buf[start] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    start
}

pub(super) fn group_order(a: (&[u8], &[u8]), b: (&[u8], &[u8])) -> Ordering {
    name_order(a.0, b.0).then_with(|| name_order(a.1, b.1))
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

pub(super) fn fallback<'a>(value: &'a str, missing: &'a str) -> &'a str {
    if value.is_empty() { missing } else { value }
}

const _: () = assert!(core::mem::size_of::<Compact>() <= 1712 + 768 + 768 + 640);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn group_text_eviction_keeps_exact_suffixes_and_the_first_file() {
        let mut index = Compact::EMPTY;
        index.open(LibraryView::Albums);
        let mut artist = [b'x'; 271];
        let mut overflow = false;
        for (suffix, cluster) in b"EDCBAA".iter().zip(2..=7) {
            artist[270] = *suffix;
            index.insert_group(
                Entry::from_file(cluster, 123).file_key(),
                (b"Shared", &artist),
                &mut overflow,
                &mut || {},
            );
        }
        assert!(overflow);
        assert_eq!(index.rows(), 3);
        assert_eq!(
            [0, 1, 2].map(|row| index.representative(row)),
            [Some(6), Some(5), Some(4)]
        );
        let mut cutoff = GroupCutoff::default();
        index.advance_group_cutoff(&mut cutoff);
        artist[270] = b'C';
        assert_eq!(index.group_cutoff(cutoff), (&b"Shared"[..], &artist[..]));
    }

    #[test]
    fn unused_slots_do_not_supply_performer_metadata_after_recovery() {
        let mut index = Compact::EMPTY;
        index.open(LibraryView::Albums);
        index.insert_group(
            Entry::from_file(2, 123).file_key(),
            (b"Album", b"Artist"),
            &mut false,
            &mut || {},
        );
        assert_eq!(index.len, 1);
        assert_eq!(index.entries[0].performer, u16::MAX);
        let mut snapshot = Snapshot::EMPTY;
        index.snapshot(&mut snapshot);
        index.clear();
        index.open(LibraryView::Albums);
        index.recover(&snapshot, &mut || {});
        assert_eq!(index.rows(), 1);
        assert_eq!(index.title(0), "Album");
        assert_eq!(index.entries[0].performer, u16::MAX);
        assert_eq!(index.track(1), None);
    }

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
        let mut calls = 0;
        index.open_serviced(LibraryView::AllTracks, &mut || calls += 1);
        // One service per insertion plus at most five comparisons per row.
        assert!(calls <= 32 * 6);
        for row in 0..31 {
            assert_eq!(index.track(row), Some(row + 1));
        }
        assert_eq!(index.position(selected), Some(31));
        assert!(!index.insert(FileKey::EMPTY, Tags::default(), "Overflow"));
        assert_eq!(index.position(selected), Some(31));
        let entry = index.entry(31).unwrap();
        assert_eq!((entry.first_cluster(), entry.size), (9, 100));
    }

    #[test]
    fn listening_labels_follow_pinned_queue_slots_after_eviction() {
        let mut index = Compact::EMPTY;
        let names = HintNames {
            folder: *b"MY ALBUM",
            ..HintNames::EMPTY
        };
        for (title, artist) in [("First", "Featured Soloist é"), ("Second", "")] {
            assert!(index.insert_serviced(
                FileKey::EMPTY,
                Tags {
                    title,
                    artist,
                    album_artist: if artist.is_empty() {
                        ""
                    } else {
                        "Various Artists"
                    },
                    ..Tags::default()
                },
                title,
                names,
                &mut || {},
            ));
        }
        assert_eq!(index.secondary_for_slot(1), "Featured Soloist é");
        assert_eq!(index.secondary_for_slot(2), "MY ALBUM");

        index.pin(&mut || {});
        index.next_page();
        assert!(index.insert(
            FileKey::EMPTY,
            Tags {
                artist: "Different artist",
                ..Tags::default()
            },
            "Different track",
        ));
        assert_eq!(index.secondary_for_slot(1), "Featured Solois");
        assert_eq!(index.secondary_for_slot(2), "MY ALBUM");
        index.unpin();
        assert_eq!(index.secondary_for_slot(1), "Different artist");
    }

    #[test]
    fn coincident_short_path_hints_use_stable_slot_numbers() {
        let mut index = Compact::EMPTY;
        let names = HintNames {
            filename: *b"SAMEFILE",
            folder: *b"SAMELEAF",
            top_folder: *b"SAMEROOT",
        };
        for (slot, track) in [(1, 2), (2, 1)] {
            assert!(index.insert_serviced(
                Entry::from_file(slot + 9, 100).file_key(),
                Tags {
                    title: if slot == 1 { "Shared" } else { "Sharéd" },
                    track: Some(track),
                    ..Tags::default()
                },
                "SameFile.wav",
                names,
                &mut || {},
            ));
        }
        let mut hint = [0; HINT_BYTES];
        index.open(LibraryView::Albums);
        assert_eq!(index.hint(0, &mut hint), 0);
        index.enter(0);
        let len = index.hint(0, &mut hint);
        assert_eq!(&hint[..len], b"#02 DIR SAMELEAF");
        let len = index.hint(1, &mut hint);
        assert_eq!(&hint[..len], b"#01 DIR SAMELEAF");
        assert_eq!(index.entry(0).unwrap().first_cluster(), 11);
        assert_eq!(index.entry(1).unwrap().first_cluster(), 10);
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
