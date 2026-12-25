//! Sector zero commits the occupied catalog payload in sectors 1..=255.
use super::*;
use crate::fat::Entry;

const MAGIC: &[u8; 8] = b"ODIDX011";
const SEED: u32 = 0x811c9dc5;
const RECORD_BYTES: usize = 43;

fn checksum(mut sum: u32, bytes: &[u8]) -> u32 {
    for &byte in bytes {
        sum = (sum ^ u32::from(byte)).wrapping_mul(0x01000193);
    }
    sum
}

fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}
fn dword(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

impl Record {
    fn encode(self) -> [u8; RECORD_BYTES] {
        let mut bytes = [0; RECORD_BYTES];
        let entry = self.file.entry();
        for (slot, n) in
            bytes[..12]
                .chunks_exact_mut(4)
                .zip([entry.first_cluster(), entry.size, self.stamp])
        {
            slot.copy_from_slice(&n.to_le_bytes());
        }
        for (slot, n) in bytes[12..24].chunks_exact_mut(2).zip([
            self.title,
            self.performer,
            self.artist,
            self.album,
            self.disc,
            self.track,
        ]) {
            slot.copy_from_slice(&n.to_le_bytes());
        }
        bytes[24] = self.present;
        bytes[25..].copy_from_slice(&self.names);
        bytes
    }

    fn decode(b: &[u8; RECORD_BYTES]) -> Self {
        Self {
            file: Entry::from_file(dword(b, 0), dword(b, 4)).file_key(),
            stamp: dword(b, 8),
            title: word(b, 12),
            performer: word(b, 14),
            artist: word(b, 16),
            album: word(b, 18),
            disc: word(b, 20),
            track: word(b, 22),
            present: b[24],
            names: b[25..].try_into().unwrap(),
        }
    }
}

impl Catalog {
    pub(in crate::library::player) fn save(
        &self,
        id: [u32; 5],
        stage: &mut [u8; 512],
        mut write: impl FnMut(u32, &[u8; 512]) -> bool,
    ) -> bool {
        stage.fill(0);
        stage[..8].copy_from_slice(MAGIC);
        if !write(0, stage) {
            return false;
        }
        let mut sector = 1;
        let mut pos = 0;
        let mut sum = SEED;
        let mut put = |mut data: &[u8]| {
            sum = checksum(sum, data);
            while !data.is_empty() {
                let n = (512 - pos).min(data.len());
                stage[pos..pos + n].copy_from_slice(&data[..n]);
                pos += n;
                data = &data[n..];
                if pos == 512 {
                    if !write(sector, stage) {
                        return false;
                    }
                    sector += 1;
                    pos = 0;
                }
            }
            true
        };
        for r in &self.records[..self.len()] {
            if !put(&r.encode()) {
                return false;
            }
        }
        for (groups, order, len) in [
            (&self.artists, &self.artist_order, self.artists_len),
            (&self.albums, &self.album_order, self.albums_len),
        ] {
            for (g, &index) in groups.iter().zip(order).take(usize::from(len)) {
                for n in [g.label, g.representative, g.owner, index] {
                    if !put(&n.to_le_bytes()) {
                        return false;
                    }
                }
            }
        }
        if !put(&self.text[..usize::from(self.used)]) {
            return false;
        }
        if pos != 0 {
            stage[pos..].fill(0);
            if !write(sector, stage) {
                return false;
            }
        }
        stage.fill(0);
        stage[..8].copy_from_slice(MAGIC);
        stage[8] = 1;
        for (s, n) in stage[12..32].chunks_exact_mut(4).zip(id) {
            s.copy_from_slice(&n.to_le_bytes())
        }
        for (s, n) in stage[32..40].chunks_exact_mut(2).zip([
            self.tracks_len,
            self.artists_len,
            self.albums_len,
            self.used,
        ]) {
            s.copy_from_slice(&n.to_le_bytes())
        }
        let digest = checksum(sum, &stage[..40]);
        stage[40..44].copy_from_slice(&digest.to_le_bytes());
        write(0, stage)
    }

    pub(in crate::library::player) fn load(
        &mut self,
        id: [u32; 5],
        stage: &mut [u8; 512],
        mut read: impl FnMut(u32, &mut [u8; 512]) -> bool,
    ) -> bool {
        self.reset();
        if !read(0, stage)
            || &stage[..8] != MAGIC
            || stage[8..12] != [1, 0, 0, 0]
            || stage[44..].iter().any(|&b| b != 0)
            || id
                .iter()
                .enumerate()
                .any(|(i, &n)| dword(stage, 12 + i * 4) != n)
        {
            return false;
        }
        let header: [u8; 40] = stage[..40].try_into().unwrap();
        let expected = dword(stage, 40);
        let [tracks, artists, albums, used] = [32, 34, 36, 38].map(|i| word(stage, i));
        if usize::from(tracks) > TRACKS
            || usize::from(artists) > ARTISTS
            || usize::from(albums) > ALBUMS
            || usize::from(used) > TEXT
        {
            return false;
        }
        let mut sector = 0;
        let mut pos = 512;
        let mut sum = SEED;
        let mut get = |mut dst: &mut [u8]| {
            while !dst.is_empty() {
                if pos == 512 {
                    sector += 1;
                    if !read(sector, stage) {
                        return false;
                    }
                    pos = 0
                }
                let n = (512 - pos).min(dst.len());
                let (head, tail) = dst.split_at_mut(n);
                head.copy_from_slice(&stage[pos..pos + n]);
                sum = checksum(sum, head);
                pos += n;
                dst = tail;
            }
            true
        };
        for r in &mut self.records[..usize::from(tracks)] {
            let mut b = [0; RECORD_BYTES];
            if !get(&mut b) {
                return false;
            }
            *r = Record::decode(&b);
        }
        for (groups, order, len) in [
            (&mut self.artists, &mut self.artist_order, artists),
            (&mut self.albums, &mut self.album_order, albums),
        ] {
            for (g, index) in groups.iter_mut().zip(order).take(usize::from(len)) {
                let mut b = [0; 8];
                if !get(&mut b) {
                    return false;
                }
                *g = Group {
                    label: word(&b, 0),
                    representative: word(&b, 2),
                    owner: word(&b, 4),
                };
                *index = word(&b, 6);
            }
        }
        if !get(&mut self.text[..usize::from(used)]) || checksum(sum, &header) != expected {
            return false;
        }
        self.tracks_len = tracks;
        self.artists_len = artists;
        self.albums_len = albums;
        self.used = used;
        if !self.validate_snapshot() {
            self.reset();
            return false;
        }
        true
    }

    // Replay append order. Every reference must point to its entire original label.
    fn consume_label(&self, pos: &mut usize, label: u16) -> bool {
        let text = &self.text[..usize::from(self.used)];
        if usize::from(label) != *pos || *pos + 2 > text.len() {
            return false;
        }
        let end = *pos + 2 + usize::from(word(text, *pos));
        if end > text.len()
            || end == *pos + 2
            || core::str::from_utf8(&text[*pos + 2..end]).is_err()
        {
            return false;
        }
        *pos = end;
        true
    }

    fn validate_snapshot(&mut self) -> bool {
        let mut pos = 0;
        let (mut artists, mut albums) = (0, 0);
        for i in 0..self.tracks_len {
            let r = self.records[usize::from(i)];
            // Labels are packed by offset. A surviving group may have
            // lost its original first track during incremental reconciliation.
            while pos < usize::from(r.title) {
                if artists < self.artists_len
                    && self.artists[artists as usize].label as usize == pos
                {
                    let g = self.artists[artists as usize];
                    if g.owner != 0
                        || g.representative >= self.tracks_len
                        || self.records[g.representative as usize].artist != artists
                        || !self.consume_label(&mut pos, g.label)
                    {
                        return false;
                    }
                    artists += 1;
                } else if albums < self.albums_len
                    && self.albums[albums as usize].label as usize == pos
                {
                    let g = self.albums[albums as usize];
                    if g.owner >= artists
                        || g.representative >= self.tracks_len
                        || self.records[g.representative as usize].album != albums
                        || !self.consume_label(&mut pos, g.label)
                    {
                        return false;
                    }
                    albums += 1;
                } else {
                    return false;
                }
            }
            if r.artist >= artists || r.album >= albums {
                return false;
            }
            let artist = self.artists[r.artist as usize];
            let album = self.albums[r.album as usize];
            if artist.representative > i || album.representative > i || album.owner != r.artist {
                return false;
            }
            if !self.consume_label(&mut pos, r.title)
                || (r.performer != u16::MAX
                    && r.performer != artist.label
                    && !self.consume_label(&mut pos, r.performer))
            {
                return false;
            }
            if r.present > 3
                || (r.present & 1 == 0 && r.disc != 0)
                || (r.present & 2 == 0 && r.track != 0)
            {
                return false;
            }
            let hints = r.hints();
            for stem in [hints.filename, hints.folder, hints.top_folder] {
                let mut padding = false;
                for byte in stem {
                    if byte == 0 {
                        padding = true;
                    } else if padding || !matches!(byte, b'A'..=b'Z' | b'0'..=b'9' | b'&' | b'-') {
                        return false;
                    }
                }
            }
            let cluster = self.cluster(i);
            if !(2..0x0fff_fff0).contains(&cluster) {
                return false;
            }
            let mut bucket = (cluster.wrapping_mul(0x9e37_79b9) >> 21) as usize;
            while self.keys[bucket] != 0 {
                if self.cluster(self.keys[bucket] - 1) == cluster {
                    return false;
                }
                bucket = (bucket + 1) % self.keys.len();
            }
            self.keys[bucket] = i + 1;
        }
        if artists != self.artists_len || albums != self.albums_len || pos != usize::from(self.used)
        {
            return false;
        }
        for (groups, order, len, is_album) in [
            (&self.artists, &self.artist_order, artists, false),
            (&self.albums, &self.album_order, albums, true),
        ] {
            let mut previous = None;
            for &index in &order[..usize::from(len)] {
                if index >= len {
                    return false;
                }
                let g = groups[usize::from(index)];
                let owner = if is_album {
                    self.label(self.artists[usize::from(g.owner)].label)
                } else {
                    ""
                };
                let key = (self.label(g.label).as_bytes(), owner.as_bytes());
                if previous.is_some_and(|p| !group_order(p, key).is_lt()) {
                    return false;
                }
                previous = Some(key);
            }
        }
        true
    }
}

const _: () = assert!(TRACKS * RECORD_BYTES + (ARTISTS + ALBUMS) * 8 + TEXT <= 255 * 512);

#[cfg(test)]
mod tests {
    use super::*;

    const ID: [u32; 5] = [5, 4, 3, 2, 1];

    fn populate(c: &mut Catalog, count: u32) {
        for i in 0..count {
            assert!(c.add(
                Entry::from_file(i + 2, 123 + i).file_key(),
                Tags {
                    artist: "Singer",
                    album_artist: if i == 0 { "Z" } else { "A" },
                    album: "Live",
                    title: "Été",
                    track: Some(2),
                    ..Tags::default()
                },
                "x",
                HintNames::EMPTY,
                &mut || {}
            ));
            c.records[i as usize].stamp = i + 100;
        }
    }

    #[test]
    fn publishes_last_and_restores_rows_and_hash() {
        let mut c = Catalog::EMPTY;
        populate(&mut c, 16);
        let mut disk = [[0xee; 512]; 8];
        let mut stage = [0xaa; 512];
        let mut writes = 0;
        assert!(c.save(ID, &mut stage, |s, b| {
            if writes == 0 {
                assert_eq!(s, 0);
                assert_eq!(&b[..8], MAGIC);
                assert!(b[8..].iter().all(|&n| n == 0))
            }
            disk[s as usize] = *b;
            writes += 1;
            true
        }));
        let size = c.len() * RECORD_BYTES
            + usize::from(c.artists_len + c.albums_len) * 8
            + usize::from(c.used);
        let sectors = size.div_ceil(512);
        assert_eq!(writes, sectors + 2);
        assert!(disk[sectors][size % 512..].iter().all(|&n| n == 0));
        assert!(c.load(ID, &mut stage, |s, b| {
            *b = disk[s as usize];
            true
        }));
        assert_eq!(c.len(), 16);
        assert_eq!(c.records[15].stamp, 115);
        let (file, tags, _) = c.row([0, 0], 0, &mut || {}).unwrap();
        assert_eq!(file.entry().size, 124);
        assert_eq!(
            (tags.title, tags.artist, tags.album_artist),
            ("Été", "Singer", "A")
        );
        assert!(!c.add(file, Tags::default(), "x", HintNames::EMPTY, &mut || {}));
        assert!(!c.load([0; 5], &mut stage, |s, b| {
            *b = disk[s as usize];
            true
        }));
        assert_eq!(c.len(), 0);
        for failed in 1..=sectors {
            assert!(!c.load(ID, &mut stage, |s, b| {
                *b = disk[s as usize];
                s as usize != failed
            }));
            assert_eq!(c.len(), 0);
        }
        populate(&mut c, 1);
        assert!(!c.save(ID, &mut stage, |s, b| {
            if s == 0 {
                disk[0] = *b;
                true
            } else {
                false
            }
        }));
        assert!(!c.load(ID, &mut stage, |s, b| {
            *b = disk[s as usize];
            true
        }));
    }

    #[test]
    fn rejects_corrupt_and_inconsistent_payloads() {
        let mut c = Catalog::EMPTY;
        populate(&mut c, 2);
        let mut disk = [[0; 512]; 2];
        let mut stage = [0; 512];
        assert!(c.save(ID, &mut stage, |s, b| {
            disk[s as usize] = *b;
            true
        }));
        let len = 2 * RECORD_BYTES + 32 + usize::from(c.used);
        let groups = 2 * RECORD_BYTES;
        // Duplicate cluster, interior text pointer, invalid artist, flags, order,
        // representative, owner, and malformed UTF-8, each with a fresh checksum.
        for (offset, value) in [
            (RECORD_BYTES, 2),
            (12, 1),
            (16, 8),
            (24, 4),
            (26, b'A'),
            (groups + 6, 0),
            (groups + 2, 1),
            (groups + 4, 1),
            (groups + 32 + 2, 255),
        ] {
            let mut bad = disk;
            bad[1][offset] = value;
            let sum = checksum(checksum(SEED, &bad[1][..len]), &bad[0][..40]);
            bad[0][40..44].copy_from_slice(&sum.to_le_bytes());
            assert!(
                !c.load(ID, &mut stage, |s, b| {
                    *b = bad[s as usize];
                    true
                }),
                "offset {offset}"
            );
            assert_eq!(c.len(), 0);
        }
        disk[1][8] ^= 1;
        assert!(!c.load(ID, &mut stage, |s, b| {
            *b = disk[s as usize];
            true
        }));
    }
}
