//! Mount-local index for complete Artists and Albums views.
use core::cmp::Ordering;

use crate::fat::FileKey;

const TRACKS: usize = 768;
const ARTISTS: usize = 64;
const ALBUMS: usize = 128;
const GROUPS: usize = ARTISTS + ALBUMS;
const NO_ARTIST: u8 = u8::MAX;
const TEXT: usize = 2048;
const BUILDING: u8 = 0;
const INVALID: u8 = 1;
const READY: u8 = 2;

#[derive(Clone, Copy)]
struct Track {
    file: FileKey,
    disc: u16,
    track: u16,
    album: u8,
    codec: u8,
    // Bit 0 marks a present disc and bit 1 a present track.
    present: u8,
    fingerprint: u8,
}

impl Track {
    const EMPTY: Self = Self {
        file: FileKey::EMPTY,
        disc: 0,
        track: 0,
        album: 0,
        codec: 0,
        present: 0,
        fingerprint: 0,
    };

    // The track number breaks ties after the album, disc and presence bit.
    fn order(&self) -> u32 {
        (u32::from(self.album) << 17)
            | (u32::from(self.disc.max(1)) << 1)
            | u32::from(self.present & 2 == 0)
    }
}

#[derive(Clone, Copy)]
struct Group {
    text_start: u16,
    text_end: u16,
    rep: u16,
    track_start: u16,
    track_count: u16,
    artist: u8,
    names: bool,
}

impl Group {
    const EMPTY: Self = Self {
        text_start: 0,
        text_end: 0,
        rep: 0,
        track_start: 0,
        track_count: 0,
        artist: 0,
        names: false,
    };
}

pub(super) struct Catalog {
    tracks: [Track; TRACKS],
    track_order: [u16; TRACKS],
    // Artist IDs start at zero. Album IDs start at ARTISTS.
    groups: [Group; GROUPS],
    group_order: [u8; GROUPS],
    text: [u8; TEXT],
    used: u16,
    tracks_len: u16,
    artists_len: u8,
    albums_len: u8,
    state: u8,
}

impl Catalog {
    pub(super) const EMPTY: Self = Self {
        tracks: [Track::EMPTY; TRACKS],
        track_order: [0; TRACKS],
        groups: [Group::EMPTY; GROUPS],
        group_order: [0; GROUPS],
        text: [0; TEXT],
        used: 0,
        tracks_len: 0,
        artists_len: 0,
        albums_len: 0,
        state: BUILDING,
    };

    pub(super) fn ready(&self) -> bool {
        self.state == READY
    }

    pub(super) fn rejected(&self) -> bool {
        self.state == INVALID
    }

    /// Discard coverage. Start another build with EMPTY.
    pub(super) fn invalidate(&mut self) {
        self.state = INVALID;
    }

    /// Accept one file in scan order. Any failed admission poisons the build.
    pub(super) fn add(
        &mut self,
        file: FileKey,
        codec: u8,
        artist: &str,
        album: &str,
        disc: Option<u16>,
        track: Option<u16>,
    ) {
        if self.state != BUILDING {
            self.invalidate();
            return;
        }
        let id = usize::from(self.tracks_len);
        let first = cluster(file);
        if id == TRACKS || first < 2 || self.tracks[..id].iter().any(|t| cluster(t.file) == first) {
            self.invalidate();
            return;
        }
        let Some(artist) = self.group(artist, NO_ARTIST) else {
            self.invalidate();
            return;
        };
        let Some(album) = self.group(album, artist) else {
            self.invalidate();
            return;
        };
        let entry = Track {
            file,
            disc: disc.unwrap_or(0),
            track: track.unwrap_or(0),
            album,
            codec,
            fingerprint: 0,
            present: u8::from(disc.is_some()) | (u8::from(track.is_some()) << 1),
        };
        let order = entry.order();
        // Insert after equal keys so disk order survives ties.
        let mut pos = 0;
        let mut end = id;
        while pos < end {
            let mid = (pos + end) / 2;
            let previous = &self.tracks[usize::from(self.track_order[mid])];
            let previous_order = previous.order();
            if previous_order < order || previous_order == order && previous.track <= entry.track {
                pos = mid + 1;
            } else {
                end = mid;
            }
        }
        self.track_order.copy_within(pos..id, pos + 1);
        self.track_order[pos] = self.tracks_len;
        self.tracks[id] = entry;
        self.tracks_len += 1;
        self.groups[usize::from(album)].track_count += 1;
    }

    // A collision only costs a conventional directory scan for this album.
    // Compare the same normalized glyphs the OLED uses to identify duplicates.
    pub(super) fn note_title(&mut self, title: &str) {
        if self.state != BUILDING {
            return;
        }
        let last = usize::from(self.tracks_len) - 1;
        let album = self.tracks[last].album;
        let hash = opendac::ui::music_characters(title)
            .fold(0u8, |h, c| h.wrapping_mul(31).wrapping_add(c));
        self.tracks[last].fingerprint = hash;
        self.groups[usize::from(album)].names |= !opendac::ui::readable_music_label(title)
            || self.tracks[..last]
                .iter()
                .any(|t| t.album == album && t.fingerprint == hash);
    }

    pub(super) fn needs_names(&self, album: u32) -> bool {
        album != 0
            && self.groups[ARTISTS..ARTISTS + usize::from(self.albums_len)]
                .iter()
                .any(|g| g.names && self.group_cluster(g) == album)
    }

    pub(super) fn finish(&mut self) {
        if self.state != BUILDING {
            return;
        }
        let mut start = 0;
        for group in &mut self.groups[ARTISTS..ARTISTS + usize::from(self.albums_len)] {
            group.track_start = start;
            start += group.track_count;
        }
        self.state = READY;
    }

    /// Group selectors are the first admitted cluster for each group.
    /// Return that representative for a group row and the actual file for a track.
    pub(super) fn row(
        &self,
        [artist_key, album_key]: [u32; 2],
        standalone_albums: bool,
        mut offset: usize,
    ) -> Option<(FileKey, u8, &str, &str)> {
        if !self.ready()
            || (standalone_albums && artist_key != 0)
            || (!standalone_albums && artist_key == 0 && album_key != 0)
        {
            return None;
        }

        let order = if !standalone_albums && artist_key == 0 {
            &self.group_order[..usize::from(self.artists_len)]
        } else {
            &self.group_order[ARTISTS..ARTISTS + usize::from(self.albums_len)]
        };
        for &id in order {
            let group = &self.groups[usize::from(id)];
            if artist_key != 0
                && self.group_cluster(&self.groups[usize::from(group.artist)]) != artist_key
            {
                continue;
            }
            if album_key == 0 {
                if offset == 0 {
                    return Some(self.row_for(group.rep));
                }
                offset -= 1;
            } else if self.group_cluster(group) == album_key {
                if offset >= usize::from(group.track_count) {
                    return None;
                }
                return Some(
                    self.row_for(self.track_order[usize::from(group.track_start) + offset]),
                );
            }
        }
        None
    }

    fn row_for(&self, id: u16) -> (FileKey, u8, &str, &str) {
        let track = &self.tracks[usize::from(id)];
        let album = &self.groups[usize::from(track.album)];
        (
            track.file,
            track.codec,
            self.label(&self.groups[usize::from(album.artist)]),
            self.label(album),
        )
    }

    fn group_cluster(&self, group: &Group) -> u32 {
        cluster(self.tracks[usize::from(group.rep)].file)
    }

    fn label(&self, group: &Group) -> &str {
        let bytes = &self.text[usize::from(group.text_start)..usize::from(group.text_end)];
        core::str::from_utf8(bytes).unwrap_or("")
    }

    fn group(&mut self, name: &str, owner: u8) -> Option<u8> {
        let (base, count, capacity) = if owner == NO_ARTIST {
            (0, self.artists_len, ARTISTS)
        } else {
            (ARTISTS, self.albums_len, ALBUMS)
        };
        let end = base + usize::from(count);
        let mut pos = base;
        // Group lists are short. Search in display order to find both the
        // exact identity and insertion point without a second ordering pass.
        while pos < end {
            let id = self.group_order[pos];
            let group = &self.groups[usize::from(id)];
            let order = name_order(self.label(group), name);
            match order {
                Ordering::Equal if group.artist == owner => return Some(id),
                Ordering::Equal => {
                    if name_order(
                        self.label(&self.groups[usize::from(group.artist)]),
                        self.label(&self.groups[usize::from(owner)]),
                    )
                    .is_gt()
                    {
                        break;
                    }
                }
                Ordering::Greater => break,
                Ordering::Less => {}
            }
            pos += 1;
        }
        if usize::from(count) == capacity {
            return None;
        }
        let start = usize::from(self.used);
        if name.len() >= TEXT - start {
            return None;
        }
        let text_end = start + name.len();
        self.text[start..text_end].copy_from_slice(name.as_bytes());
        self.text[text_end] = 0;
        self.used = (text_end + 1) as u16;
        self.groups[end] = Group {
            text_start: start as u16,
            text_end: text_end as u16,
            rep: self.tracks_len,
            artist: owner,
            ..Group::EMPTY
        };
        self.group_order.copy_within(pos..end, pos + 1);
        self.group_order[pos] = end as u8;
        if owner != NO_ARTIST {
            self.albums_len += 1;
        } else {
            self.artists_len += 1;
        }
        Some(end as u8)
    }
}

fn cluster(file: FileKey) -> u32 {
    file.entry().first_cluster()
}

// Match the browser's ASCII-folded display order while keeping identity exact.
fn name_order(a: &str, b: &str) -> Ordering {
    let mut exact = Ordering::Equal;
    for (&left, &right) in a.as_bytes().iter().zip(b.as_bytes()) {
        if left != right {
            let folded = left.to_ascii_lowercase().cmp(&right.to_ascii_lowercase());
            if folded != Ordering::Equal {
                return folded;
            }
            if exact == Ordering::Equal {
                exact = left.cmp(&right);
            }
        }
    }
    a.len().cmp(&b.len()).then(exact)
}

const _: () = assert!(core::mem::size_of::<Track>() == 16);
const _: () = assert!(core::mem::size_of::<Catalog>() <= 18_560);
const _: () = assert!(!core::mem::needs_drop::<Catalog>());

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fat::Entry;

    fn file(cluster: u32) -> FileKey {
        Entry::from_file(cluster, 123).file_key()
    }

    fn row(catalog: &Catalog, keys: [u32; 2], standalone: bool, offset: usize) -> Option<u32> {
        catalog
            .row(keys, standalone, offset)
            .map(|row| cluster(row.0))
    }

    #[test]
    fn exact_groups_keep_first_representatives_and_sorted_rows() {
        let mut catalog = Catalog::EMPTY;
        for (first, artist, album, disc, track) in [
            (2, "beta", "Shared", Some(1), Some(1)),
            (3, "Alpha", "Shared", Some(2), Some(1)),
            (4, "Alpha", "Shared", None, Some(u16::MAX)),
            (5, "Alpha", "Shared", Some(1), None),
            (6, "Alpha", "Shared", Some(1), Some(0)),
            (7, "Alpha", "Shared", None, Some(0)),
            (8, "Alpha", "earlier", Some(1), Some(1)),
            (9, "alpha", "Shared", Some(1), Some(1)),
            (10, "Alpha", "shared", Some(u16::MAX), Some(1)),
        ] {
            catalog.add(file(first), first as u8, artist, album, disc, track);
        }
        assert!(!catalog.ready());
        assert_eq!(row(&catalog, [0, 0], false, 0), None);
        catalog.finish();
        catalog.finish();
        assert!(catalog.ready());

        assert_eq!(
            [0, 1, 2, 3].map(|i| row(&catalog, [0, 0], false, i)),
            [Some(3), Some(9), Some(2), None]
        );
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(|i| row(&catalog, [0, 0], true, i)),
            [Some(8), Some(3), Some(9), Some(2), Some(10), None]
        );
        assert_eq!(
            [0, 1, 2, 3].map(|i| row(&catalog, [3, 0], false, i)),
            [Some(8), Some(3), Some(10), None]
        );
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(|i| row(&catalog, [3, 3], false, i)),
            [Some(6), Some(7), Some(4), Some(5), Some(3), None]
        );
        assert_eq!(row(&catalog, [0, 3], true, 0), Some(6));
        assert_eq!(row(&catalog, [2, 3], false, 0), None);
        assert_eq!(row(&catalog, [6, 3], false, 0), None);
        assert_eq!(row(&catalog, [0, 3], false, 0), None);
        assert_eq!(row(&catalog, [3, 3], true, 0), None);
        assert_eq!(row(&catalog, [0, 0], true, usize::MAX), None);

        let (file, codec, artist, album) = catalog.row([0, 3], true, 0).unwrap();
        assert_eq!(
            (file.entry().size, codec, artist, album),
            (123, 6, "Alpha", "Shared")
        );
        catalog.invalidate();
        catalog.finish();
        assert!(!catalog.ready());
        assert_eq!(row(&catalog, [0, 0], false, 0), None);
    }

    #[test]
    fn all_capacity_limits_fail_closed() {
        for (limit, make_artist, make_album) in [
            (TRACKS, false, false),
            (ARTISTS, true, false),
            (ALBUMS, false, true),
        ] {
            let mut catalog = Catalog::EMPTY;
            for i in 0..=limit {
                let name = [b'a' + (i / 26 % 26) as u8, b'a' + (i % 26) as u8];
                let name = core::str::from_utf8(&name).unwrap();
                let artist = if make_artist { name } else { "" };
                let album = if make_album { name } else { "" };
                catalog.add(file(i as u32 + 2), 0, artist, album, None, None);
                assert_eq!(catalog.state == BUILDING, i < limit);
            }
            catalog.finish();
            assert!(!catalog.ready());
            assert_eq!(row(&catalog, [0, 0], false, 0), None);
        }

        let mut catalog = Catalog::EMPTY;
        let name = [b'x'; TEXT - 2];
        let name = core::str::from_utf8(&name).unwrap();
        catalog.add(file(2), 0, "", name, None, None);
        catalog.add(file(3), 0, "", name, None, None);
        assert_eq!(usize::from(catalog.used), TEXT);
        catalog.add(file(4), 0, "", "new", None, None);
        catalog.finish();
        assert!(!catalog.ready());
    }

    #[test]
    fn last_track_is_available_at_exact_capacity() {
        let mut catalog = Catalog::EMPTY;
        for i in 0..TRACKS {
            catalog.add(
                file(i as u32 + 2),
                0,
                "",
                "",
                None,
                Some((TRACKS - i) as u16),
            );
        }
        catalog.finish();
        assert!(catalog.ready());
        assert_eq!(row(&catalog, [0, 2], true, 0), Some(TRACKS as u32 + 1));
        assert_eq!(row(&catalog, [0, 2], true, TRACKS - 1), Some(2));
        assert_eq!(row(&catalog, [0, 2], true, TRACKS), None);
    }

    #[test]
    fn strings_are_complete_and_unusable_keys_poison_the_build() {
        let mut catalog = Catalog::EMPTY;
        catalog.add(file(2), 255, "é\0a", "雪", None, None);
        catalog.add(file(3), 0, "é\0b", "雪", None, None);
        catalog.finish();
        assert_eq!(catalog.row([0, 0], false, 0).unwrap().2, "é\0a");
        assert_eq!(catalog.row([0, 0], false, 1).unwrap().2, "é\0b");

        for unusable in [FileKey::EMPTY, file(1), Entry::from_file(2, 999).file_key()] {
            let mut catalog = Catalog::EMPTY;
            catalog.add(file(2), 0, "Artist", "Album", None, None);
            catalog.add(unusable, 0, "Different", "Album", None, None);
            catalog.add(file(3), 0, "", "", None, None);
            catalog.finish();
            assert!(!catalog.ready());
        }
    }
}
