use super::{Error, FRAME_BYTES, PcmRange, SAMPLE_RATE};
use crate::decode_core::Stereo;

/// One offer of valid, signed, left-justified stereo PCM for a fixed-rate
/// session. The low 16 bits of PCM16 and the low 8 bits of PCM24 are zero.
/// The sink owns gain, slot packing, padding and playout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PcmChunk<'a> {
    pub generation: u32,
    pub frames: &'a [Stereo],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PcmStep {
    Pending,
    /// Bytes read or a complete offer accepted.
    Progress,
    Backpressure,
    /// Every frame accepted. The sink may still have PCM to play.
    End,
    Stopped,
    /// A previous poll returned an error. This source cannot resume.
    Faulted,
}

enum State {
    Active,
    Stopped,
    Faulted,
}

/// Bounded foreground adapter for a validated 48 kHz stereo PCM16 range.
/// The session retains storage ownership until it confirms storage idle.
pub struct PcmSource {
    offset: u64,
    remaining: u64,
    generation: u32,
    start: usize,
    end: usize,
    state: State,
}

impl PcmSource {
    pub const RATE_HZ: u32 = SAMPLE_RATE;
    pub const MAX_FRAMES: usize = 32;

    pub fn new(range: PcmRange, generation: u32) -> Self {
        Self {
            offset: range.offset,
            remaining: u64::from(range.frames) * u64::from(FRAME_BYTES),
            generation,
            start: 0,
            end: 0,
            state: State::Active,
        }
    }

    /// Discard buffered data and prevent future callbacks. The caller
    /// must retire any storage operation started on an earlier poll.
    pub fn stop(&mut self) {
        self.state = State::Stopped;
    }

    /// Perform at most one read or one PCM offer. Keep the same staging
    /// buffer exclusively assigned to this source across calls. Pending
    /// reads are retried at the same offset and length. A rejected offer
    /// leaves all its frames staged for the next poll.
    pub fn poll<E>(
        &mut self,
        stage: &mut [u8; 512],
        read: impl FnOnce(u64, &mut [u8]) -> Result<Option<usize>, E>,
        accept: impl FnOnce(PcmChunk<'_>) -> bool,
    ) -> Result<PcmStep, Error<E>> {
        match self.state {
            State::Stopped => return Ok(PcmStep::Stopped),
            State::Faulted => return Ok(PcmStep::Faulted),
            State::Active => {}
        }
        let result = self.poll_active(stage, read, accept);
        if result.is_err() {
            self.state = State::Faulted;
        }
        result
    }

    fn poll_active<E>(
        &mut self,
        stage: &mut [u8; 512],
        read: impl FnOnce(u64, &mut [u8]) -> Result<Option<usize>, E>,
        accept: impl FnOnce(PcmChunk<'_>) -> bool,
    ) -> Result<PcmStep, Error<E>> {
        let available = self.end - self.start;
        let count = (available / FRAME_BYTES as usize).min(Self::MAX_FRAMES);
        if count != 0 {
            let next = self.start + count * FRAME_BYTES as usize;
            let mut frames = [[0; 2]; Self::MAX_FRAMES];
            for (frame, &[l0, l1, r0, r1]) in frames[..count]
                .iter_mut()
                .zip(stage[self.start..next].as_chunks::<4>().0)
            {
                *frame = [
                    i32::from(i16::from_le_bytes([l0, l1])) << 16,
                    i32::from(i16::from_le_bytes([r0, r1])) << 16,
                ];
            }
            if !accept(PcmChunk {
                generation: self.generation,
                frames: &frames[..count],
            }) {
                return Ok(PcmStep::Backpressure);
            }
            self.start = next;
            return Ok(PcmStep::Progress);
        }
        if self.remaining == 0 {
            debug_assert_eq!(available, 0);
            return Ok(PcmStep::End);
        }
        if self.offset.checked_add(self.remaining).is_none() {
            return Err(Error::InvalidRiff);
        }

        // Move at most three unconsumed bytes ahead of the next read.
        stage.copy_within(self.start..self.end, 0);
        self.start = 0;
        self.end = available;
        let len = self.remaining.min((stage.len() - available) as u64) as usize;
        let Some(n) =
            read(self.offset, &mut stage[available..available + len]).map_err(Error::Source)?
        else {
            return Ok(PcmStep::Pending);
        };
        if n == 0 {
            return Err(Error::Truncated);
        }
        if n > len {
            return Err(Error::InvalidReadCount);
        }
        self.offset += n as u64;
        self.remaining -= n as u64;
        self.end += n;
        Ok(PcmStep::Progress)
    }
}
