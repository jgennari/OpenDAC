//! Admit an MPEG stream before arming native playback.

use super::{FileCursor, Volume};

use opendac_board::decode_core::{hardware::CompressedPlan, mp3::OutputPolicy};

use opendac_board::fat::FileStep;

use opendac_board::mp3::{DURATION_PREFIX, audio_start, playback_duration};

pub(super) struct Admission {
    filled: usize,
    offset: u32,
}

impl Admission {
    pub(super) fn new(prefix: &[u8], size: u32) -> Option<Self> {
        let offset = audio_start(prefix, size)?;
        Some(Self { filled: 0, offset })
    }

    pub(super) fn poll(
        &mut self,
        volume: &mut Volume,
        file: &mut FileCursor,
        stage: &mut [u8; 512],
    ) -> Result<Option<(CompressedPlan, u32)>, ()> {
        let size = file.byte_len() as u32;
        let left = size - self.offset;
        let want = (left as usize).min(DURATION_PREFIX);
        let n = match volume
            .poll_file(
                file,
                u64::from(self.offset) + self.filled as u64,
                &mut stage[self.filled..want],
            )
            .map_err(|_| ())?
        {
            FileStep::Pending => return Ok(None),
            FileStep::Read(0) => return Err(()),
            FileStep::Read(n) => n,
        };
        self.filled += n;
        if self.filled < want {
            return Ok(None);
        }
        let (rate, frames) = playback_duration(&stage[..want], left).ok_or(())?;
        let policy = match rate {
            44_100 | 48_000 => OutputPolicy::Native,
            _ => OutputPolicy::Convert48k,
        };
        let plan = CompressedPlan::mp3(self.offset, size, rate, policy).map_err(|_| ())?;
        Ok(Some((plan, frames)))
    }
}
