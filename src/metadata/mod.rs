//! Bounded WAV INFO parsing and an in-memory music index.

mod index;
mod wave;

pub use index::{Album, Index, IndexError, PathId, Track};
pub use wave::{InfoError, InfoReader, MAX_CHUNKS, MAX_TAG_BYTES, WaveInfo, read_wave_info};

/// Empty strings and absent numbers represent missing metadata.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Tags<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub album_artist: &'a str,
    pub disc: Option<u16>,
    pub track: Option<u16>,
}

// Unicode White_Space (PropList.txt). The ranges avoid pulling the standard
// library's whitespace table into the player. Tests compare against Rust.
fn is_white_space(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}'..='\u{000D}' | ' ' | '\u{0085}' | '\u{00A0}' | '\u{1680}'
            | '\u{2000}'..='\u{200A}' | '\u{2028}'..='\u{2029}' | '\u{202F}'
            | '\u{205F}' | '\u{3000}'
    )
}

#[inline(never)]
fn trim_text(value: &str) -> &str {
    value.trim_matches(is_white_space)
}

/// Trim a text tag and reject empty values and embedded control characters.
#[inline(never)]
pub fn clean_text_tag(value: &str) -> Option<&str> {
    let value = trim_text(value);
    (!value.is_empty() && !value.chars().any(char::is_control)).then_some(value)
}

/// Parse a track or disc number using the portion before an optional total.
#[inline(never)]
pub fn track_number(value: &str) -> Option<u16> {
    let end = value
        .bytes()
        .position(|byte| byte == b'/')
        .unwrap_or(value.len());
    value.get(..end)?.parse().ok()
}

#[cfg(test)]
mod tests;
