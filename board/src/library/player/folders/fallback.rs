//! Fill gaps during catalog traversal. Files always shows the original name.
use super::*;

// Retain three levels, enough for Music/Artist/Album or Artist/Album/Disc N.
pub(super) struct Path([[u8; 20]; if PAGED { 3 } else { 0 }]);

impl Path {
    pub const EMPTY: Self = Self([[0; 20]; if PAGED { 3 } else { 0 }]);

    pub fn enter(&mut self, depth: usize, name: &str) {
        if let Some(slot) = self.0.get_mut(depth - 1) {
            let n = name.floor_char_boundary(slot.len() - 1);
            slot[0] = n as u8;
            slot[1..=n].copy_from_slice(&name.as_bytes()[..n]);
        }
    }

    fn level(&self, i: usize) -> &str {
        let slot = &self.0[i];
        core::str::from_utf8(&slot[1..=slot[0] as usize]).unwrap()
    }

    #[inline(never)]
    pub fn fill<'a>(&'a self, depth: usize, filename: &'a str, mut tags: Tags<'a>) -> Tags<'a> {
        if !tags.title.is_empty()
            && !tags.album.is_empty()
            && (!tags.artist.is_empty() || !tags.album_artist.is_empty())
        {
            return tags;
        }
        let mut title = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
        let digits = title.bytes().take_while(u8::is_ascii_digit).count();
        if (1..=3).contains(&digits) {
            let rest = &title[digits..];
            let trimmed = rest.trim_start_matches([' ', '.', '-', '_']);
            if trimmed.len() != rest.len() && !trimmed.is_empty() {
                title = trimmed;
            }
        }
        if (1..=3).contains(&depth) {
            let first = usize::from(
                ["music", "audio", "mp3", "albums", "artists", "flac"]
                    .iter()
                    .any(|s| self.level(0).eq_ignore_ascii_case(s)),
            );
            let mut end = depth;
            if disc(self.level(end - 1)) {
                end -= 1;
            }
            if end > first && end <= first + 2 {
                let artist = self.level(first);
                if !disc(artist) && !artist.contains('~') {
                    if tags.artist.is_empty() && tags.album_artist.is_empty() {
                        tags.artist = artist;
                    }
                    if end == first + 2 && tags.album.is_empty() {
                        tags.album = self.level(first + 1);
                    }
                    if let Some(prefix) = title.get(..artist.len())
                        && prefix.eq_ignore_ascii_case(artist)
                        && let Some(song) = title[artist.len()..].strip_prefix(" - ")
                        && !song.is_empty()
                    {
                        title = song;
                    }
                }
            }
        }
        if tags.title.is_empty() {
            tags.title = title;
        }
        tags
    }
}

fn disc(s: &str) -> bool {
    ["disc", "disk", "cd"].iter().any(|p| {
        if !s
            .get(..p.len())
            .is_some_and(|part| part.eq_ignore_ascii_case(p))
        {
            return false;
        }
        let n = s[p.len()..].trim_start_matches(' ');
        !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metadata_fallback() {
        let mut path = Path::EMPTY;
        path.enter(1, "Music");
        assert_eq!(path.fill(1, "1979.mp3", Tags::default()).artist, "");
        path.enter(2, "A Long Artist");
        let flat = path.fill(2, "02. A Long Artist - Tune.mp3", Tags::default());
        assert_eq!(
            (flat.artist, flat.album, flat.title),
            ("A Long Artist", "", "Tune")
        );
        path.enter(3, "CD 1");
        assert_eq!(path.fill(3, "A - B.wav", Tags::default()).album, "");
        path.enter(3, "Record");
        let album = path.fill(3, "A - B.wav", Tags::default());
        assert_eq!(
            (album.artist, album.album, album.title),
            ("A Long Artist", "Record", "A - B")
        );
        let tagged = Tags {
            album_artist: "Various",
            artist: "Guest",
            title: "Track",
            album: "Compilation",
            ..Tags::default()
        };
        assert_eq!(path.fill(3, "01.a.mp3", tagged), tagged);
    }
}
