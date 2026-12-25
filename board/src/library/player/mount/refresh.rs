//! Reuse unchanged tracks without opening their audio files.
use super::*;
impl Catalog {
    pub(in crate::library::player) fn set_stamp(&mut self, stamp: u32) {
        self.records[self.len() - 1].stamp = stamp;
    }
    pub(in crate::library::player) fn find_file(
        &self,
        first: u32,
        size: u32,
    ) -> Option<(usize, u32)> {
        let mut bucket = (first.wrapping_mul(0x9e37_79b9) >> 21) as usize;
        while self.keys[bucket] != 0 {
            let i = usize::from(self.keys[bucket] - 1);
            let r = self.records[i];
            if self.cluster(i as u16) == first {
                return (r.file.entry().size == size).then_some((i, r.stamp));
            }
            bucket = (bucket + 1) % self.keys.len();
        }
        None
    }

    /// Keep only verified records. Reuse the hash buckets as the old-to-new
    /// group map, then rebuild the cluster table with the new track indices.
    #[inline(never)]
    pub(in crate::library::player) fn retain_verified(&mut self, keep: impl Fn(usize) -> bool) {
        let mut n = 0;
        for i in 0..self.len() {
            if keep(i) {
                self.records[n] = self.records[i];
                n += 1;
            }
        }
        self.tracks_len = n as u16;
        for artists in [true, false] {
            let (groups, order, len) = if artists {
                (
                    &mut self.artists,
                    &mut self.artist_order,
                    &mut self.artists_len,
                )
            } else {
                (
                    &mut self.albums,
                    &mut self.album_order,
                    &mut self.albums_len,
                )
            };
            let count = *len as usize;
            for g in &mut groups[..count] {
                g.representative = u16::MAX;
            }
            for (i, r) in self.records[..n].iter().enumerate().rev() {
                let g = &mut groups[if artists { r.artist } else { r.album } as usize];
                g.representative = i as u16;
                if !artists {
                    g.owner = r.artist;
                }
            }
            *len = 0;
            for i in 0..count {
                self.keys[i] = u16::MAX;
                if groups[i].representative != u16::MAX {
                    groups[*len as usize] = groups[i];
                    self.keys[i] = *len;
                    *len += 1;
                }
            }
            let mut next = 0;
            for i in 0..count {
                let id = self.keys[order[i] as usize];
                if id != u16::MAX {
                    order[next] = id;
                    next += 1;
                }
            }
            for r in &mut self.records[..n] {
                let id = if artists { &mut r.artist } else { &mut r.album };
                *id = self.keys[*id as usize];
            }
        }
        self.pack_labels();
        self.keys.fill(0);
        for i in 0..n {
            let mut bucket = (self.cluster(i as u16).wrapping_mul(0x9e37_79b9) >> 21) as usize;
            while self.keys[bucket] != 0 {
                bucket = (bucket + 1) % self.keys.len();
            }
            self.keys[bucket] = i as u16 + 1;
        }
    }

    // Merge three monotonically increasing offset streams. An artist or
    // album can outlive its original representative after a deletion.
    fn pack_labels(&mut self) {
        let (mut a, mut b, mut dst) = (0, 0, 0);
        for r in &mut self.records[..self.tracks_len as usize] {
            if r.performer == self.artists[r.artist as usize].label {
                r.performer = u16::MAX - 1;
            }
        }
        for r in &mut self.records[..self.tracks_len as usize] {
            loop {
                let artist = self.artists[..self.artists_len as usize].get_mut(a);
                let album = self.albums[..self.albums_len as usize].get_mut(b);
                let x = artist.as_ref().map_or(u16::MAX, |g| g.label);
                let y = album.as_ref().map_or(u16::MAX, |g| g.label);
                if x.min(y) >= r.title {
                    break;
                }
                let label = if x < y {
                    a += 1;
                    &mut artist.unwrap().label
                } else {
                    b += 1;
                    &mut album.unwrap().label
                };
                move_label(&mut self.text, &mut dst, label);
            }
            move_label(&mut self.text, &mut dst, &mut r.title);
            if r.performer == u16::MAX - 1 {
                r.performer = self.artists[r.artist as usize].label;
            } else if r.performer != u16::MAX {
                move_label(&mut self.text, &mut dst, &mut r.performer);
            }
        }
        self.used = dst as u16;
    }
}
fn move_label(text: &mut [u8], dst: &mut usize, label: &mut u16) {
    let start = *label as usize;
    let len = 2 + u16::from_le_bytes([text[start], text[start + 1]]) as usize;
    text.copy_within(start..start + len, *dst);
    *label = *dst as u16;
    *dst += len;
}
