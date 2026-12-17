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

#[cfg(test)]
mod tests;
