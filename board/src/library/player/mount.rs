//! Mount-wide metadata retained for library paging.

use opendac::metadata::Tags;

use crate::fat::FileKey;

use super::compact::{HintNames, fallback, group_order};

mod refresh;
mod snapshot;
pub(super) const TRACKS: usize = 1200;
const ARTISTS: usize = 1024;
const ALBUMS: usize = 1024;
const TEXT: usize = 45 * 1024;

#[derive(Clone, Copy)]
struct Record {
    stamp: u32,
    file: FileKey,
    title: u16,
    performer: u16,
    artist: u16,
    album: u16,
    disc: u16,
    track: u16,
    present: u8,
    names: [u8; 18],
}

#[cfg(test)]
impl Record {
    const EMPTY: Self = Self {
        stamp: 0,
        file: FileKey::EMPTY,
        title: 0,
        performer: 0,
        artist: 0,
        album: 0,
        disc: 0,
        track: 0,
        present: 0,
        names: [0; 18],
    };
}

#[derive(Clone, Copy)]
struct Group {
    label: u16,
    representative: u16,
    owner: u16,
}

#[cfg(test)]
impl Group {
    const EMPTY: Self = Self {
        label: 0,
        representative: 0,
        owner: 0,
    };
}

pub(super) struct Catalog {
    keys: [u16; 2048],
    records: [Record; TRACKS],
    artists: [Group; ARTISTS],
    albums: [Group; ALBUMS],
    artist_order: [u16; ARTISTS],
    album_order: [u16; ALBUMS],
    text: [u8; TEXT],
    used: u16,
    tracks_len: u16,
    artists_len: u16,
    albums_len: u16,
}

impl Catalog {
    #[cfg(test)]
    pub(super) const EMPTY: Self = Self {
        keys: [0; 2048],
        records: [Record::EMPTY; TRACKS],
        artists: [Group::EMPTY; ARTISTS],
        albums: [Group::EMPTY; ALBUMS],
        artist_order: [0; ARTISTS],
        album_order: [0; ALBUMS],
        text: [0; TEXT],
        used: 0,
        tracks_len: 0,
        artists_len: 0,
        albums_len: 0,
    };

    pub(super) fn reset(&mut self) {
        self.keys.fill(0);
        self.used = 0;
        self.tracks_len = 0;
        self.artists_len = 0;
        self.albums_len = 0;
    }

    pub(super) fn len(&self) -> usize {
        usize::from(self.tracks_len)
    }

    pub(super) fn add(
        &mut self,
        file: FileKey,
        tags: Tags<'_>,
        filename: &str,
        names: HintNames,
        service: &mut dyn FnMut(),
    ) -> bool {
        if self.len() == TRACKS || file.entry().first_cluster() < 2 {
            return false;
        }
        // Reject ambiguous group representatives (cross-linked FAT entries).
        let cluster = file.entry().first_cluster();
        let Err(bucket) = self.probe(cluster, Some(service)) else {
            return false;
        };
        let saved = (self.used, self.artists_len, self.albums_len);
        let title = if opendac::ui::readable_music_label(tags.title)
            || !opendac::ui::readable_music_label(filename)
        {
            fallback(tags.title, fallback(filename, "Unknown Track"))
        } else {
            filename
        };
        let artist = fallback(tags.album_artist, fallback(tags.artist, "Unknown Artist"));
        let album = fallback(tags.album, "Unknown Album");
        let Some(artist_id) = self.artist(artist, service) else {
            self.rollback(saved);
            return false;
        };
        let Some(album_id) = self.album(album, artist_id, service) else {
            self.rollback(saved);
            return false;
        };
        let Some(title_id) = self.append(title, service) else {
            self.rollback(saved);
            return false;
        };
        let performer = fallback(tags.artist, tags.album_artist);
        let performer_id = if performer.is_empty() {
            u16::MAX
        } else if performer == artist {
            self.artists[usize::from(artist_id)].label
        } else {
            let Some(id) = self.append(performer, service) else {
                self.rollback(saved);
                return false;
            };
            id
        };
        self.records[self.len()] = Record {
            stamp: 0,
            file,
            title: title_id,
            performer: performer_id,
            artist: artist_id,
            album: album_id,
            disc: tags.disc.unwrap_or(0),
            track: tags.track.unwrap_or(0),
            present: u8::from(tags.disc.is_some()) | (u8::from(tags.track.is_some()) << 1),
            names: pack(names),
        };
        self.tracks_len += 1;
        self.keys[bucket] = self.tracks_len;
        true
    }

    pub(super) fn row(
        &self,
        [artist_key, album_key]: [u32; 2],
        mut offset: usize,
        service: &mut dyn FnMut(),
    ) -> Option<(FileKey, Tags<'_>, HintNames)> {
        if artist_key == 0 && album_key == 0 {
            let id = *self.artist_order[..usize::from(self.artists_len)].get(offset)?;
            return self.record(self.artists[usize::from(id)].representative);
        } else if album_key == 0 {
            if artist_key == u32::MAX {
                let id = *self.album_order[..usize::from(self.albums_len)].get(offset)?;
                return self.record(self.albums[usize::from(id)].representative);
            }
            for &id in &self.album_order[..usize::from(self.albums_len)] {
                service();
                let group = self.albums[usize::from(id)];
                if self.cluster(self.artists[usize::from(group.owner)].representative) != artist_key
                {
                    continue;
                }
                if offset == 0 {
                    return self.record(group.representative);
                }
                offset -= 1;
            }
        } else if artist_key != 0 {
            let (album_id, _) = self.albums[..usize::from(self.albums_len)]
                .iter()
                .enumerate()
                .find(|(_, g)| {
                    service();
                    self.cluster(g.representative) == album_key
                        && (artist_key == u32::MAX
                            || self.cluster(self.artists[usize::from(g.owner)].representative)
                                == artist_key)
                })?;
            for record in &self.records[..self.len()] {
                service();
                if usize::from(record.album) != album_id {
                    continue;
                }
                if offset == 0 {
                    return Some(self.as_row(record));
                }
                offset -= 1;
            }
        }
        None
    }

    fn record(&self, id: u16) -> Option<(FileKey, Tags<'_>, HintNames)> {
        self.records
            .get(usize::from(id))
            .filter(|_| id < self.tracks_len)
            .map(|r| self.as_row(r))
    }
    fn as_row(&self, r: &Record) -> (FileKey, Tags<'_>, HintNames) {
        (
            r.file,
            Tags {
                title: self.label(r.title),
                artist: if r.performer == u16::MAX {
                    ""
                } else {
                    self.label(r.performer)
                },
                album: self.label(self.albums[usize::from(r.album)].label),
                album_artist: self.label(self.artists[usize::from(r.artist)].label),
                disc: (r.present & 1 != 0).then_some(r.disc),
                track: (r.present & 2 != 0).then_some(r.track),
            },
            r.hints(),
        )
    }
    fn cluster(&self, id: u16) -> u32 {
        self.records[usize::from(id)].file.entry().first_cluster()
    }
    /// Return the matching record index or the vacant bucket for insertion.
    #[inline(never)]
    fn probe(&self, cluster: u32, mut service: Option<&mut dyn FnMut()>) -> Result<usize, usize> {
        let mut bucket = Self::first_bucket(cluster);
        while self.keys[bucket] != 0 {
            if let Some(service) = &mut service {
                service();
            }
            let i = self.keys[bucket] - 1;
            if self.cluster(i) == cluster {
                return Ok(usize::from(i));
            }
            bucket = (bucket + 1) % self.keys.len();
        }
        Err(bucket)
    }

    fn first_bucket(cluster: u32) -> usize {
        (cluster.wrapping_mul(0x9e37_79b9) >> 21) as usize
    }

    fn label(&self, start: u16) -> &str {
        let pos = usize::from(start);
        let len = u16::from_le_bytes([self.text[pos], self.text[pos + 1]]) as usize;
        core::str::from_utf8(&self.text[pos + 2..pos + 2 + len]).unwrap_or("")
    }
    fn append(&mut self, value: &str, service: &mut dyn FnMut()) -> Option<u16> {
        service();
        let value = &value[..value.floor_char_boundary(u16::MAX as usize)];
        let start = usize::from(self.used);
        let end = start.checked_add(2 + value.len())?;
        if end > TEXT {
            return None;
        }
        self.text[start..start + 2].copy_from_slice(&(value.len() as u16).to_le_bytes());
        self.text[start + 2..end].copy_from_slice(value.as_bytes());
        self.used = end as u16;
        Some(start as u16)
    }
    fn rollback(&mut self, saved: (u16, u16, u16)) {
        if self.artists_len != saved.1 {
            let pos = self.artist_order[..usize::from(self.artists_len)]
                .iter()
                .position(|&id| id == saved.1)
                .unwrap();
            self.artist_order
                .copy_within(pos + 1..usize::from(self.artists_len), pos);
        }
        if self.albums_len != saved.2 {
            let pos = self.album_order[..usize::from(self.albums_len)]
                .iter()
                .position(|&id| id == saved.2)
                .unwrap();
            self.album_order
                .copy_within(pos + 1..usize::from(self.albums_len), pos);
        }
        self.used = saved.0;
        self.artists_len = saved.1;
        self.albums_len = saved.2;
    }
    fn artist(&mut self, name: &str, service: &mut dyn FnMut()) -> Option<u16> {
        let order = &self.artist_order[..usize::from(self.artists_len)];
        let pos = match order.binary_search_by(|&id| {
            service();
            group_order(
                (
                    self.label(self.artists[usize::from(id)].label).as_bytes(),
                    b"",
                ),
                (name.as_bytes(), b""),
            )
        }) {
            Ok(i) => return Some(order[i]),
            Err(i) => i,
        };
        let id = self.artists_len;
        if usize::from(id) == ARTISTS {
            return None;
        }
        let label = self.append(name, service)?;
        self.artists[usize::from(id)] = Group {
            label,
            representative: self.tracks_len,
            owner: 0,
        };
        self.artist_order.copy_within(pos..usize::from(id), pos + 1);
        self.artist_order[pos] = id;
        self.artists_len += 1;
        Some(id)
    }
    fn album(&mut self, name: &str, owner: u16, service: &mut dyn FnMut()) -> Option<u16> {
        let order = &self.album_order[..usize::from(self.albums_len)];
        let pos = match order.binary_search_by(|&id| {
            service();
            let other = self.albums[usize::from(id)];
            group_order(
                (
                    self.label(other.label).as_bytes(),
                    self.label(self.artists[usize::from(other.owner)].label)
                        .as_bytes(),
                ),
                (
                    name.as_bytes(),
                    self.label(self.artists[usize::from(owner)].label)
                        .as_bytes(),
                ),
            )
        }) {
            Ok(i) => return Some(order[i]),
            Err(i) => i,
        };
        let id = self.albums_len;
        if usize::from(id) == ALBUMS {
            return None;
        }
        let label = self.append(name, service)?;
        self.albums[usize::from(id)] = Group {
            label,
            representative: self.tracks_len,
            owner,
        };
        self.album_order.copy_within(pos..usize::from(id), pos + 1);
        self.album_order[pos] = id;
        self.albums_len += 1;
        Some(id)
    }
}

const _: () = assert!(core::mem::size_of::<Catalog>() <= 122 * 1024);
const _: () = assert!(!core::mem::needs_drop::<Catalog>());

/// The short-name alphabet fits six bits. Packing four characters in
/// three bytes leaves the original text budget intact with 32-bit stamps.
fn pack(hints: HintNames) -> [u8; 18] {
    let mut result = [0; 18];
    for (dst, src) in
        result
            .chunks_exact_mut(6)
            .zip([hints.filename, hints.folder, hints.top_folder])
    {
        for (bytes, chars) in dst.chunks_exact_mut(3).zip(src.chunks_exact(4)) {
            let mut word = 0u32;
            for &c in chars {
                word = word << 6 | u32::from(c & 63);
            }
            bytes.copy_from_slice(&word.to_le_bytes()[..3]);
        }
    }
    result
}

impl Record {
    fn hints(&self) -> HintNames {
        let mut hints = HintNames {
            filename: [0; 8],
            folder: [0; 8],
            top_folder: [0; 8],
        };
        for (dst, src) in [
            &mut hints.filename,
            &mut hints.folder,
            &mut hints.top_folder,
        ]
        .into_iter()
        .zip(self.names.chunks_exact(6))
        {
            for (chars, bytes) in dst.chunks_exact_mut(4).zip(src.chunks_exact(3)) {
                let mut word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]);
                for ch in chars.iter_mut().rev() {
                    let c = (word & 63) as u8;
                    *ch = if (1..=26).contains(&c) { c + 64 } else { c };
                    word >>= 6;
                }
            }
        }
        hints
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::fat::Entry;

    fn file(cluster: u32) -> FileKey {
        Entry::from_file(cluster, 123).file_key()
    }
    fn row(c: &Catalog, keys: [u32; 2], offset: usize) -> Option<u32> {
        c.row(keys, offset, &mut || {})
            .map(|r| r.0.entry().first_cluster())
    }

    #[test]
    fn grouping_preserves_case_order_and_album_admission_order() {
        let mut c = Catalog::EMPTY;
        for (cluster, artist, album, title) in [
            (2, "beta", "Shared", "B"),
            (3, "Alpha", "Shared", "A"),
            (4, "Alpha", "Shared", "C"),
            (5, "Alpha", "earlier", "D"),
            (6, "alpha", "Shared", "E"),
        ] {
            assert!(c.add(
                file(cluster),
                Tags {
                    title,
                    artist,
                    album,
                    ..Tags::default()
                },
                "file",
                HintNames::EMPTY,
                &mut || {}
            ));
        }
        assert_eq!(
            [0, 1, 2, 3].map(|i| row(&c, [0, 0], i)),
            [Some(3), Some(6), Some(2), None]
        );
        assert_eq!(
            [0, 1, 2, 3, 4].map(|i| row(&c, [u32::MAX, 0], i)),
            [Some(5), Some(3), Some(6), Some(2), None]
        );
        assert_eq!(
            [0, 1, 2].map(|i| row(&c, [3, 0], i)),
            [Some(5), Some(3), None]
        );
        assert_eq!(
            [0, 1, 2].map(|i| row(&c, [3, 3], i)),
            [Some(3), Some(4), None]
        );
        assert_eq!(row(&c, [2, 3], 0), None);
        c.reset();
        assert_eq!(c.len(), 0);
        assert_eq!(row(&c, [0, 0], 0), None);
    }

    #[test]
    fn full_metadata_and_limits() {
        let mut c = Catalog::EMPTY;
        let names = HintNames {
            filename: *b"TRACK001",
            folder: *b"FOLDER01",
            top_folder: *b"TOPFOLD1",
        };
        assert!(c.add(
            file(2),
            Tags {
                title: "",
                artist: "Performer",
                album_artist: "Owner",
                album: "Album",
                disc: Some(2),
                track: Some(7)
            },
            "File Title",
            names,
            &mut || {}
        ));
        let (_, tags, got_names) = c.row([u32::MAX, 2], 0, &mut || {}).unwrap();
        assert_eq!(
            (
                tags.title,
                tags.artist,
                tags.album_artist,
                tags.album,
                tags.disc,
                tags.track
            ),
            (
                "File Title",
                "Performer",
                "Owner",
                "Album",
                Some(2),
                Some(7)
            )
        );
        assert_eq!(got_names.filename, names.filename);
        c.reset();
        for i in 0..TRACKS {
            assert!(c.add(
                file(i as u32 + 2),
                Tags::default(),
                "x",
                HintNames::EMPTY,
                &mut || {}
            ));
        }
        assert!(!c.add(
            file(5000),
            Tags::default(),
            "x",
            HintNames::EMPTY,
            &mut || {}
        ));
        assert_eq!(c.len(), TRACKS);
    }

    #[test]
    fn groups_exceed_old_limits_and_failed_admission_keeps_catalog() {
        let mut c = Catalog::EMPTY;
        for i in 0..129 {
            let name = [b'A' + (i / 26) as u8, b'A' + (i % 26) as u8];
            let name = core::str::from_utf8(&name).unwrap();
            assert!(c.add(
                file(i as u32 + 2),
                Tags {
                    artist: name,
                    album: name,
                    ..Tags::default()
                },
                "x",
                HintNames::EMPTY,
                &mut || {}
            ));
        }
        assert_eq!(c.artists_len, 129);
        assert_eq!(c.albums_len, 129);
        assert_eq!(row(&c, [0, 0], 128), Some(130));
        let huge = [b'x'; TEXT];
        let huge = core::str::from_utf8(&huge).unwrap();
        assert!(!c.add(
            file(1000),
            Tags {
                artist: "New",
                album: "New",
                title: huge,
                ..Tags::default()
            },
            "x",
            HintNames::EMPTY,
            &mut || {}
        ));
        assert_eq!(c.len(), 129);
        assert_eq!(row(&c, [0, 0], 128), Some(130));
    }
}
