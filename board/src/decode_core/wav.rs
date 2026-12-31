//! PCM16 WAV worker over the same sequential read protocol as compressed audio.

use super::{DecodePoll, Decoder, Fault, PCM_FRAMES, Stereo};

pub(super) struct Wav<'a> {
    next: u32,
    end: u32,
    filled: usize,
    bytes: &'a mut [u8; PCM_FRAMES * 4],
}

impl<'a> Wav<'a> {
    pub(super) fn new(start: u32, end: u32, bytes: &'a mut [u8; PCM_FRAMES * 4]) -> Self {
        Self {
            next: start,
            end,
            filled: 0,
            bytes,
        }
    }
}

impl Decoder for Wav<'_> {
    fn poll(
        &mut self,
        mut read: impl FnMut(u32, &mut [u8]) -> Result<usize, Fault>,
        pcm: &mut [Stereo],
    ) -> Result<DecodePoll, Fault> {
        let available = self.filled + (self.end - self.next) as usize;
        let target = available.min(pcm.len().min(PCM_FRAMES) * 4);
        if target == 0 {
            return Ok(DecodePoll::End);
        }
        let count = read(self.next, &mut self.bytes[self.filled..target])?;
        self.filled += count;
        self.next += count as u32;
        if self.filled != target {
            return Ok(DecodePoll::Pending);
        }
        for (frame, &[l0, l1, r0, r1]) in
            pcm.iter_mut().zip(self.bytes[..target].as_chunks::<4>().0)
        {
            *frame = [
                i32::from(i16::from_le_bytes([l0, l1])) << 16,
                i32::from(i16::from_le_bytes([r0, r1])) << 16,
            ];
        }
        self.filled = 0;
        Ok(DecodePoll::Pcm(target / 4))
    }
}
