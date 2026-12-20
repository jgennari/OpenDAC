//! Opt-in Core A scheduler for native FLAC. The caller owns codec isolation,
//! clock and pad transitions, the worker lifecycle, and the storage scheduler.

#![cfg(any(feature = "live-player", not(target_arch = "arm")))]

use crate::{
    codec::native::{Format, pack_pcm24},
    decode_core::{Client, Status},
    fat::{self, BlockDevice, FileCursor, FileStep, OwnedFat32},
    flac::StreamInfo,
    i2s::dma::{self, BLOCK_FRAMES, Playback},
    panel_bus::Registers,
    sd::{Host, StreamingCard, StreamingError},
};

/// One validated format for the decoder, CS43131, I²S1 and DMA deadlines.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Profile(Format);

impl Profile {
    pub fn from_stream(info: StreamInfo) -> Option<Self> {
        // STREAMINFO admits stereo PCM16 and PCM24. The existing native
        // images keep FLAC16 on the legacy route for deployment preflight.
        if !cfg!(feature = "audio-engine-output-irq") && info.bits_per_sample() != 24 {
            return None;
        }
        Format::from_hz(info.rate).map(Self)
    }

    pub const fn format(self) -> Format {
        self.0
    }

    pub const fn dma_rate(self) -> dma::Rate {
        match self.0 {
            Format::Hz44100 => dma::Rate::Hz44100,
            Format::Hz48000 => dma::Rate::Hz48000,
            Format::Hz88200 => dma::Rate::Hz88200,
            Format::Hz96000 => dma::Rate::Hz96000,
        }
    }
}

/// CPU-owned aggregation space. Put this beside the DMA and decoder arenas
/// in static RAM on-device. It can be reused after the track is retired.
pub type Staging = [[u32; 2]; BLOCK_FRAMES];

/// Switch a dedicated card to bounded CMD17 polling. Call only after
/// synchronous mount/metadata I/O completes. The owner must shut the card
/// down before reusing its controller.
pub fn enable_sd_streaming<H: Host>(card: &StreamingCard<H>) {
    card.enable_streaming();
}

/// Read callback for native playback, including through `Session::poll_input`.
/// Mount and select the file before the first call. Keep the volume dedicated
/// to the same cursor until the track ends, and use the same offset on a retry.
pub fn poll_sd_file<H: Host>(
    volume: &mut OwnedFat32<StreamingCard<H>>,
    cursor: &mut FileCursor,
    offset: u32,
    dst: &mut [u8],
) -> Result<usize, fat::Error<StreamingError>> {
    enable_sd_streaming(volume.device());
    match volume.poll_file(cursor, u64::from(offset), dst) {
        Ok(FileStep::Pending) | Err(fat::Error::Device(StreamingError::Pending)) => Ok(0),
        Ok(FileStep::Read(count)) => Ok(count),
        Err(error) => Err(error),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    Worker(Status),
    Dma(dma::Error),
    Starved,
    TransportState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    End,
    Stopped,
    Failed(Fault),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    Priming,
    Running,
    Draining,
    Stopping,
    /// The original outcome is retained. Keep ownership and retry cleanup
    /// with `retry_halt` after checking the hardware and timebase.
    HaltFault {
        outcome: Outcome,
        error: dma::Error,
    },
    /// DMA is stopped and the worker has released the mailbox. Core B's
    /// stack and arena still require independent retirement confirmation.
    Complete(Outcome),
}

/// Core A's side of one explicitly armed track. Keep analog output isolated
/// and the codec manually muted during experimental service. The packed
/// data is quarter-scale but cannot establish a safe physical output level.
pub struct Track<'m, 'io, 's, R: Registers, C: FnMut() -> u32> {
    client: Client<'m>,
    playback: Playback<'io, R, C>,
    staged: &'s mut Staging,
    filled: usize,
    pcm_offset: usize,
    primed: u8,
    progress: Progress,
    outcome: Option<Outcome>,
}

impl<'m, 'io, 's, R: Registers, C: FnMut() -> u32> Track<'m, 'io, 's, R, C> {
    /// Arm a stopped transport attached at `profile.dma_rate()`. Pass the
    /// client for the same source and format as the worker. The transport
    /// remains electrically idle until data is primed and `poll` services it.
    pub fn new(
        mut client: Client<'m>,
        mut playback: Playback<'io, R, C>,
        staged: &'s mut Staging,
    ) -> Result<Self, Fault> {
        if !playback.start() {
            client.request_stop();
            return Err(Fault::TransportState);
        }
        Ok(Self {
            client,
            playback,
            staged,
            filled: 0,
            pcm_offset: 0,
            primed: 0,
            progress: Progress::Priming,
            outcome: None,
        })
    }

    pub fn counters(&self) -> dma::Counters {
        self.playback.counters()
    }

    pub fn worker_status(&self) -> Status {
        self.client.status()
    }

    /// Return the stop or fault outcome after DMA abort has stopped the
    /// transport, even if the worker has yet to acknowledge cancellation.
    pub fn halted_outcome(&self) -> Option<Outcome> {
        if self.playback.state() == dma::State::Stopped {
            self.outcome
        } else {
            None
        }
    }

    /// Service at most one source request. A pending FAT/SD operation can
    /// return `Ok(0)`. Schedule this separately from `poll` so it cannot
    /// silently extend the transport's deadline budget.
    pub fn poll_input<E>(&mut self, read: impl FnOnce(u32, &mut [u8]) -> Result<usize, E>) -> bool {
        self.outcome.is_none() && self.client.poll_input(read)
    }

    /// Advance one detached FAT cursor step. The caller schedules this only
    /// when its chosen backend can meet the residual FIFO budget. Use
    /// `poll_sd` for the native SD controller.
    pub fn poll_fat<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        cursor: &mut FileCursor,
    ) -> bool {
        self.poll_input(|offset, dst| {
            volume
                .poll_file(cursor, u64::from(offset), dst)
                .map(|step| match step {
                    FileStep::Pending => 0,
                    FileStep::Read(count) => count,
                })
        })
    }

    /// Advance one native SD poll or cached FAT step. Call `poll` between
    /// storage steps while the DMA transport is active.
    pub fn poll_sd<H: Host>(
        &mut self,
        volume: &mut OwnedFat32<StreamingCard<H>>,
        cursor: &mut FileCursor,
    ) -> bool {
        self.poll_input(|offset, dst| poll_sd_file(volume, cursor, offset, dst))
    }

    /// Suppress all future audio submissions and request worker cancellation.
    /// Continue polling until DMA and the worker acknowledge independently.
    pub fn request_stop(&mut self) {
        if self.outcome.is_none() && !matches!(self.progress, Progress::Complete(_)) {
            self.stop_with(Outcome::Stopped);
        }
    }

    pub fn retry_halt(&mut self) {
        if matches!(self.progress, Progress::HaltFault { .. }) {
            self.progress = Progress::Stopping;
        }
    }

    /// Consume at most one mailbox chunk and move at most one block to DMA.
    /// Does no file I/O or decoder work. Call within the residual FIFO deadline.
    pub fn poll(&mut self) -> Progress {
        self.advance(|_| {})
    }

    /// Host inspection of the actual DMA block before it is submitted.
    /// The frame count excludes any final padding in the block.
    #[cfg(not(target_arch = "arm"))]
    pub fn poll_traced(&mut self, queued: impl FnOnce(&[[u32; 2]])) -> Progress {
        self.advance(queued)
    }

    fn advance(&mut self, queued: impl FnOnce(&[[u32; 2]])) -> Progress {
        if matches!(
            self.progress,
            Progress::Complete(_) | Progress::HaltFault { .. }
        ) {
            return self.progress;
        }
        if let Some(outcome) = self.outcome {
            return self.halt(outcome);
        }

        // Once observed, End guarantees that the worker has published all
        // PCM. Draining may still require both mailbox slots and a partial block.
        let status = self.client.status();
        if status.is_terminal() && status != Status::End {
            return self.fail(Fault::Worker(status));
        }
        if self.progress != Progress::Draining {
            self.refill(status == Status::End, queued);
        }
        if self.progress != Progress::Priming {
            match self.playback.service() {
                Err(error) => {
                    return self.fail(Fault::Dma(error));
                }
                Ok(dma::Progress::Underflow) => {
                    return self.fail(Fault::Starved);
                }
                Ok(_) => {}
            }
            if self.progress == Progress::Draining && self.playback.state() == dma::State::Stopped {
                self.progress = Progress::Complete(Outcome::End);
            }
        }
        self.progress
    }

    fn fail(&mut self, error: Fault) -> Progress {
        let outcome = Outcome::Failed(error);
        self.stop_with(outcome);
        self.halt(outcome)
    }

    fn halt(&mut self, outcome: Outcome) -> Progress {
        self.progress = match self.playback.abort() {
            Ok(true) if self.client.status().is_terminal() => Progress::Complete(outcome),
            Ok(_) => Progress::Stopping,
            Err(error) => Progress::HaltFault { outcome, error },
        };
        self.progress
    }

    fn stop_with(&mut self, outcome: Outcome) {
        self.client.request_stop();
        self.outcome = Some(outcome);
        self.progress = Progress::Stopping;
    }

    fn refill(&mut self, eof: bool, queued: impl FnOnce(&[[u32; 2]])) {
        // A partially consumed mailbox slot stays borrowed logically until
        // the next block starts. The callback borrow itself never escapes.
        let before = self.filled;
        if self.filled < BLOCK_FRAMES {
            self.client.poll_pcm(|pcm| {
                let count = (pcm.len() - self.pcm_offset).min(BLOCK_FRAMES - self.filled);
                for (slot, frame) in self.staged[self.filled..][..count]
                    .iter_mut()
                    .zip(&pcm[self.pcm_offset..][..count])
                {
                    *slot = frame.map(|sample| pack_pcm24(sample >> 8));
                }
                self.filled += count;
                self.pcm_offset += count;
                if self.pcm_offset == pcm.len() {
                    self.pcm_offset = 0;
                    true
                } else {
                    false
                }
            });
        }
        let exhausted = eof && self.filled < BLOCK_FRAMES && self.filled == before;
        if self.filled != 0 && (self.filled == BLOCK_FRAMES || exhausted) {
            let frames = self.filled;
            if self.playback.refill_slots(|block| {
                block[..frames].copy_from_slice(&self.staged[..frames]);
                queued(&block[..frames]);
                frames
            }) != 0
            {
                self.filled = 0;
                if self.progress == Progress::Priming {
                    self.primed += 1;
                    if self.primed == 2 {
                        self.progress = Progress::Running;
                    }
                }
            }
        }
        if exhausted && self.filled == 0 {
            self.playback.finish();
            self.progress = Progress::Draining;
        }
    }
}

impl<R: Registers, C: FnMut() -> u32> Drop for Track<'_, '_, '_, R, C> {
    fn drop(&mut self) {
        self.client.request_stop();
    }
}
