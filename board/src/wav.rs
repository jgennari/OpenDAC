//! Allocation-free RIFF/WAVE reader for 48 kHz stereo PCM16.
//! Offsets are relative to a single file. The source handles sector boundaries
//! and maps file fragments to their physical locations.

use echolab::SAMPLE_RATE;

pub trait ReadAt {
    type Error;

    /// Logical file length in bytes.
    fn byte_len(&self) -> u64;

    /// Fill a prefix of `dst`, returning its length. Short reads are allowed.
    /// Zero indicates EOF. Report removal or a stale file as an error.
    fn read_at(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize, Self::Error>;
}

impl<R: ReadAt + ?Sized> ReadAt for &mut R {
    type Error = R::Error;

    fn byte_len(&self) -> u64 {
        (**self).byte_len()
    }

    fn read_at(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize, Self::Error> {
        (**self).read_at(offset, dst)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    Source(E),
    InvalidReadCount,
    Truncated,
    InvalidRiff,
    UnsupportedFormat,
    TooManyChunks,
}

fn read_exact<R: ReadAt>(
    source: &mut R,
    mut offset: u64,
    mut dst: &mut [u8],
) -> Result<(), Error<R::Error>> {
    while !dst.is_empty() {
        let n = source.read_at(offset, dst).map_err(Error::Source)?;
        if n == 0 {
            return Err(Error::Truncated);
        }
        dst = dst.get_mut(n..).ok_or(Error::InvalidReadCount)?;
        offset += n as u64;
    }
    Ok(())
}

const FRAME_BYTES: u32 = 4;
const MAX_CHUNKS: usize = 128;

#[derive(Debug)]
pub struct WavReader<R> {
    source: R,
    offset: u64,
    remaining: u32,
}

impl<R: ReadAt> WavReader<R> {
    /// Scan up to 128 chunks, skipping unknown payloads and their pad bytes.
    /// Accept one PCM fmt chunk and one whole-frame data chunk.
    pub fn open(mut source: R) -> Result<Self, Error<R::Error>> {
        let len = source.byte_len();
        if len < 12 {
            return Err(Error::Truncated);
        }
        let mut header = [0; 12];
        read_exact(&mut source, 0, &mut header)?;
        if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
            return Err(Error::InvalidRiff);
        }

        // Widen before adding offsets, even on 32-bit targets. The entire
        // container is bounded by a u32 RIFF size plus eight header bytes.
        let end = 8 + u64::from(u32::from_le_bytes(header[4..8].try_into().unwrap()));
        if end > len {
            return Err(Error::Truncated);
        }
        let mut pos = 12;
        let mut have_format = false;
        let mut data = None;
        for _ in 0..MAX_CHUNKS {
            if pos == end {
                break;
            }
            if pos + 8 > end {
                return Err(Error::InvalidRiff);
            }
            let mut chunk = [0; 8];
            read_exact(&mut source, pos, &mut chunk)?;
            let size = u32::from_le_bytes(chunk[4..].try_into().unwrap());
            let start = pos + 8;
            pos = start + u64::from(size) + u64::from(size & 1);
            if pos > end {
                return Err(Error::InvalidRiff);
            }
            match &chunk[..4] {
                b"fmt " if !have_format => {
                    if !matches!(size, 16 | 18) {
                        return Err(Error::UnsupportedFormat);
                    }
                    let mut fmt = [0; 18];
                    read_exact(&mut source, start, &mut fmt[..size as usize])?;
                    if fmt[..4] != [1, 0, 2, 0]
                        || fmt[4..8] != SAMPLE_RATE.to_le_bytes()
                        || fmt[8..12] != (SAMPLE_RATE * FRAME_BYTES).to_le_bytes()
                        || fmt[12..] != [4, 0, 16, 0, 0, 0]
                    {
                        return Err(Error::UnsupportedFormat);
                    }
                    have_format = true;
                }
                b"data" if data.is_none() && size.is_multiple_of(FRAME_BYTES) => {
                    data = Some((start, size / FRAME_BYTES));
                }
                b"fmt " | b"data" => return Err(Error::InvalidRiff),
                _ => {}
            }
        }
        if pos != end {
            return Err(Error::TooManyChunks);
        }
        if !have_format {
            return Err(Error::InvalidRiff);
        }
        let (offset, remaining) = data.ok_or(Error::InvalidRiff)?;
        Ok(Self {
            source,
            offset,
            remaining,
        })
    }

    pub fn remaining_frames(&self) -> u32 {
        self.remaining
    }

    /// Return the number of left/right frames written, leaving the tail alone.
    /// An empty destination or EOF returns zero without touching the source.
    /// On error discard this output buffer. The cursor stays at the start of
    /// the call so the same request can be retried without skipping samples.
    pub fn read_frames(&mut self, dst: &mut [[i16; 2]]) -> Result<usize, Error<R::Error>> {
        let count = dst.len().min(self.remaining as usize);
        let mut offset = self.offset;
        let mut buf = [0; 512];
        for frames in dst[..count].chunks_mut(buf.len() / FRAME_BYTES as usize) {
            let bytes = &mut buf[..frames.len() * FRAME_BYTES as usize];
            read_exact(&mut self.source, offset, bytes)?;
            offset += bytes.len() as u64;
            for (frame, b) in frames.iter_mut().zip(bytes.as_chunks::<4>().0) {
                *frame = [
                    i16::from_le_bytes([b[0], b[1]]),
                    i16::from_le_bytes([b[2], b[3]]),
                ];
            }
        }
        self.offset = offset;
        self.remaining -= count as u32;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    const FMT: &[u8] = b"\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0";

    fn chunk(file: &mut Vec<u8>, id: &[u8; 4], bytes: &[u8]) {
        file.extend(id);
        file.extend((bytes.len() as u32).to_le_bytes());
        file.extend(bytes);
        if bytes.len() % 2 == 1 {
            file.push(0);
        }
    }

    fn wave(data: &[u8]) -> Vec<u8> {
        let mut file = b"RIFF____WAVE".to_vec();
        chunk(&mut file, b"fmt ", FMT);
        chunk(&mut file, b"data", data);
        file
    }

    #[derive(Debug)]
    struct File {
        bytes: Vec<u8>,
        block: usize,
        fault: Option<(usize, Result<usize, &'static str>)>,
    }

    impl File {
        fn new(mut bytes: Vec<u8>) -> Self {
            let size = (bytes.len() - 8) as u32;
            bytes[4..8].copy_from_slice(&size.to_le_bytes());
            Self {
                bytes,
                block: 512,
                fault: None,
            }
        }
    }

    impl ReadAt for File {
        type Error = &'static str;

        fn byte_len(&self) -> u64 {
            self.bytes.len() as u64
        }

        fn read_at(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize, Self::Error> {
            let start = usize::try_from(offset).unwrap();
            assert!(start + dst.len() <= self.bytes.len());
            if let Some((at, result)) = self.fault
                && start >= at
            {
                self.fault = None;
                return result;
            }
            let n = dst.len().min(self.block - start % self.block);
            dst[..n].copy_from_slice(&self.bytes[start..start + n]);
            Ok(n)
        }
    }

    #[test]
    fn fragmented_samples_padding_pause_and_eof() {
        let mut bytes = b"RIFF____WAVE".to_vec();
        chunk(&mut bytes, b"JUNK", &[1, 2, 3]);
        chunk(&mut bytes, b"fmt ", &[FMT, &[0, 0]].concat());
        let mut pcm = Vec::new();
        for i in 0..505i16 {
            pcm.extend((i16::MIN + i).to_le_bytes());
            pcm.extend((i16::MAX - i).to_le_bytes());
        }
        chunk(&mut bytes, b"data", &pcm);
        chunk(&mut bytes, b"LIST", &[1; 5]);
        for block in [1, 3, 7, 511, 512, 513] {
            let mut file = File::new(bytes.clone());
            file.block = block;
            let mut reader = WavReader::open(&mut file).unwrap();
            let mut out = [[1, 2]; 510];
            assert_eq!(reader.read_frames(&mut out[..480]), Ok(480));
            assert_eq!(reader.read_frames(&mut []), Ok(0));
            assert_eq!(reader.remaining_frames(), 25);
            assert_eq!(reader.read_frames(&mut out[480..]), Ok(25));
            assert_eq!(reader.read_frames(&mut out), Ok(0));
            assert_eq!(reader.remaining_frames(), 0);
            for (i, frame) in out[..505].iter().enumerate() {
                assert_eq!(*frame, [i16::MIN + i as i16, i16::MAX - i as i16]);
            }
            assert_eq!(out[505..], [[1, 2]; 5]);
        }
    }

    #[test]
    fn failed_refill_does_not_advance() {
        for (fault, expected) in [
            (Err("removed"), Error::Source("removed")),
            (Ok(0), Error::Truncated),
            (Ok(5), Error::InvalidReadCount),
        ] {
            let mut file = File::new(wave(&[0; 516]));
            file.fault = Some((44 + 512, fault));
            let mut reader = WavReader::open(&mut file).unwrap();
            let mut out = [[1; 2]; 129];
            assert_eq!(reader.read_frames(&mut out), Err(expected));
            assert_eq!(reader.remaining_frames(), 129);
            assert_eq!(reader.read_frames(&mut out), Ok(129));
            assert_eq!(out, [[0; 2]; 129]);
        }
    }

    #[test]
    fn rejects_truncation_and_inconsistent_sizes() {
        let complete = File::new(wave(&[0; 4]));
        for len in 0..complete.bytes.len() {
            let mut file = File::new(complete.bytes.clone());
            file.bytes.truncate(len);
            assert_eq!(WavReader::open(&mut file).unwrap_err(), Error::Truncated);
        }
        for (offset, size) in [(4, 3u32), (4, 39), (16, u32::MAX), (40, u32::MAX)] {
            let mut file = File::new(wave(&[0; 4]));
            file.bytes[offset..offset + 4].copy_from_slice(&size.to_le_bytes());
            assert_eq!(WavReader::open(&mut file).unwrap_err(), Error::InvalidRiff);
        }
        let mut no_pad = wave(&[]);
        chunk(&mut no_pad, b"JUNK", &[0]);
        no_pad.pop();
        let mut duplicate = wave(&[]);
        chunk(&mut duplicate, b"data", &[]);
        for bytes in [wave(&[0; 3]), no_pad, duplicate, wave(&[])[..36].to_vec()] {
            assert_eq!(
                WavReader::open(&mut File::new(bytes)).unwrap_err(),
                Error::InvalidRiff
            );
        }
    }

    #[test]
    fn validates_signatures_and_every_pcm_field() {
        for index in [0, 8, 12, 36] {
            let mut file = File::new(wave(&[]));
            file.bytes[index] ^= 1;
            assert_eq!(WavReader::open(&mut file).unwrap_err(), Error::InvalidRiff);
        }
        for index in 20..36 {
            let mut file = File::new(wave(&[]));
            file.bytes[index] ^= 1;
            assert_eq!(
                WavReader::open(&mut file).unwrap_err(),
                Error::UnsupportedFormat
            );
        }
    }

    #[test]
    fn bounds_work_even_for_empty_chunks() {
        let mut bytes = wave(&[]);
        for _ in 2..MAX_CHUNKS {
            chunk(&mut bytes, b"JUNK", &[]);
        }
        assert_eq!(
            WavReader::open(&mut File::new(bytes.clone()))
                .unwrap()
                .remaining_frames(),
            0
        );
        chunk(&mut bytes, b"JUNK", &[]);
        assert_eq!(
            WavReader::open(&mut File::new(bytes)).unwrap_err(),
            Error::TooManyChunks
        );
    }
}
