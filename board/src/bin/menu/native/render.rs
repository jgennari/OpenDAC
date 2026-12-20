//! Assemble validated PCM chunks into native-rate DMA blocks. Explicit
//! silence keeps the serializer running across codec setup and teardown.
#[cfg(not(feature = "live-native-full"))]
use super::Throughput;
use super::{Dma, RESERVE_FRAMES, Reserve, ring::Ring};
use echolab_board::{
    codec::native::pack_pcm24,
    decode_core::{Client, PCM_FRAMES},
    i2s::dma::{BLOCK_FRAMES, Progress, State},
    native_pipeline::Staging,
};

#[derive(Clone, Copy)]
struct Marker {
    end: u64,
    frames: u32,
}

pub(super) struct Render {
    pub(super) dma: Dma,
    staged: &'static mut Staging,
    filled: usize,
    reserve: Ring<'static, RESERVE_FRAMES>,
    buffered: bool,
    pub(super) submissions: u32,
    pub(super) error: u32,
    enqueued: u64,
    real: [Option<Marker>; 2],
    completed: u32,
    heard_pcm: bool,
    last_pcm_end: u64,
    source_drained: bool,
    gain: i32,
}

impl Render {
    pub(super) fn new(
        mut dma: Dma,
        staged: &'static mut Staging,
        reserve: &'static mut Reserve,
        digital_only: bool,
    ) -> Self {
        dma.start();
        Self {
            dma,
            staged,
            filled: 0,
            reserve: Ring::new(reserve),
            buffered: false,
            submissions: 0,
            error: 0,
            enqueued: 0,
            real: [None; 2],
            completed: 0,
            heard_pcm: false,
            last_pcm_end: 0,
            source_drained: false,
            gain: if digital_only { 128 } else { 0 },
        }
    }

    pub(super) fn frames(&self) -> u32 {
        self.completed
    }

    pub(super) fn silence(&mut self) -> Result<(), u8> {
        if self.dma.state() != State::Running {
            return Err(24);
        }
        let count = self.dma.enqueue_silence();
        self.enqueued += count as u64;
        self.tick()
    }

    pub(super) fn play(
        &mut self,
        client: &mut Client<'_>,
        eof: bool,
        paused: bool,
        volume: u8,
        #[cfg(not(feature = "live-native-full"))] throughput: &mut Throughput,
    ) -> Result<bool, u8> {
        #[cfg(feature = "live-native-full")]
        client.poll_pcm(|pcm| self.push_pcm(pcm));
        #[cfg(not(feature = "live-native-full"))]
        {
            let mut ready = false;
            client.poll_pcm(|pcm| {
                ready = true;
                if !self.reserve.push(pcm) {
                    return false;
                }
                throughput.pcm(pcm.len());
                true
            });
            throughput.pcm_wait(ready, self.heard_pcm && !paused && !eof);
        }
        self.service_pcm(eof, paused, volume)
    }

    #[cfg(feature = "live-native-full")]
    pub(super) fn push_pcm(&mut self, pcm: &[[i32; 2]]) -> bool {
        self.reserve.push(pcm)
    }

    #[cfg(all(feature = "audio-engine", target_arch = "arm"))]
    pub(super) fn browse_reserve(&self) -> bool {
        self.reserve.free() <= RESERVE_FRAMES / 2
    }

    pub(super) fn service_pcm(&mut self, eof: bool, paused: bool, volume: u8) -> Result<bool, u8> {
        if paused && !self.source_drained {
            self.buffered = false;
            self.heard_pcm = false;
            return self.silence().map(|_| false);
        }
        // Between validated FLAC frames the decoder can publish nothing.
        // Start or resume with nearly a full ring (short files use EOF).
        self.buffered |= eof || self.reserve.free() < PCM_FRAMES;
        if !self.buffered {
            return self.silence().map(|_| false);
        }

        let pcm = self.reserve.pop(PCM_FRAMES.min(BLOCK_FRAMES - self.filled));
        let target = i32::from(volume.min(100)) * 128 / 100;
        for (out, &frame) in self.staged[self.filled..].iter_mut().zip(pcm) {
            if target == 128 && self.gain == 128 {
                // Sources have already left-justified their samples.
                *out = frame.map(|sample| (sample >> 2) as u32);
            } else {
                self.gain += (target - self.gain).signum();
                *out = frame.map(|sample| pack_pcm24(((sample >> 8) * self.gain) >> 7));
            }
        }
        self.filled += pcm.len();
        let exhausted = eof && self.filled < BLOCK_FRAMES && pcm.is_empty();
        if self.filled == BLOCK_FRAMES || (exhausted && self.filled != 0) {
            let count = self.dma.refill_slots(|block| {
                block[..self.filled].copy_from_slice(&self.staged[..self.filled]);
                self.filled
            });
            if count != 0 {
                self.filled = 0;
                self.enqueued += count as u64;
                let marker = Some(Marker {
                    end: self.enqueued,
                    frames: count as u32,
                });
                if self.real[0].is_none() {
                    self.real[0] = marker;
                } else {
                    self.real[1] = marker;
                }
                self.heard_pcm = true;
            }
        }
        self.source_drained |= exhausted && self.filled == 0;
        if self.source_drained || !self.heard_pcm {
            self.silence()?;
        } else {
            self.tick()?;
        }
        // The DMAC advances a block before its residual FIFO words have
        // been serialized. Close only after a following service boundary
        // confirms a complete zero block passed those residual words.
        Ok(self.source_drained && self.real[0].is_none() && self.tail_complete())
    }

    pub(super) fn tail_complete(&self) -> bool {
        self.real[0].is_none()
            && self.dma.counters().frames >= self.last_pcm_end + BLOCK_FRAMES as u64
    }

    fn tick(&mut self) -> Result<(), u8> {
        let result = self.dma.service_latched();
        let completed = self.dma.counters().frames;
        let mut last = None;
        while self.real[0].is_some_and(|marker| marker.end <= completed) {
            let marker = self.real[0].take().unwrap();
            self.completed = self.completed.saturating_add(marker.frames);
            self.real[0] = self.real[1].take();
            last = Some(marker.end);
        }
        if let Some(end) = last {
            self.last_pcm_end = end;
        }
        match result {
            Ok(Progress::Submitted) => {
                self.submissions = self.submissions.saturating_add(1);
                Ok(())
            }
            Ok(Progress::Underflow) => {
                self.submissions = self.submissions.saturating_add(1);
                Err(23)
            }
            Ok(_) => Ok(()),
            Err(error) => {
                self.error = error as u32 + 1;
                Err(24)
            }
        }
    }
}
