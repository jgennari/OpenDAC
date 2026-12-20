//! Assemble validated PCM chunks into native-rate DMA blocks. Explicit
//! silence keeps the serializer running across codec setup and teardown.
#[cfg(not(feature = "live-native-full"))]
use super::Throughput;
use super::{Dma, RESERVE_FRAMES, Reserve, ring::Ring};
#[cfg(target_arch = "arm")]
use echolab_board::i2s::dma::Error;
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

enum Transport {
    Direct(Dma),
    #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
    Irq(super::irq::Stream),
}

pub(super) struct Render {
    dma: Transport,
    #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
    irq_snapshot: echolab_board::i2s::dma::chain::rolling::Snapshot,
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
        Self::init(Transport::Direct(dma), staged, reserve, digital_only)
    }

    #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
    pub(super) fn new_linked(
        irq: super::irq::Stream,
        staged: &'static mut Staging,
        reserve: &'static mut Reserve,
        digital_only: bool,
    ) -> Self {
        Self::init(Transport::Irq(irq), staged, reserve, digital_only)
    }

    fn init(
        dma: Transport,
        staged: &'static mut Staging,
        reserve: &'static mut Reserve,
        digital_only: bool,
    ) -> Self {
        Self {
            dma,
            #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
            irq_snapshot: Default::default(),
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

    pub(super) fn direct(&self) -> &Dma {
        match &self.dma {
            Transport::Direct(dma) => dma,
            #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
            Transport::Irq(_) => unreachable!(),
        }
    }

    fn direct_mut(&mut self) -> &mut Dma {
        match &mut self.dma {
            Transport::Direct(dma) => dma,
            #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
            Transport::Irq(_) => unreachable!(),
        }
    }

    pub(super) fn state(&self) -> State {
        #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
        if let Transport::Irq(irq) = &self.dma {
            return irq.state();
        }
        self.direct().state()
    }

    pub(super) fn underflows(&self) -> u32 {
        #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
        if matches!(self.dma, Transport::Irq(_)) {
            use echolab_board::i2s::dma::chain::rolling::Fault;
            return u32::from(
                self.error == Fault::Starved as u32 || self.error == Error::Underrun as u32 + 1,
            );
        }
        self.direct().counters().underflows
    }

    #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
    pub(super) fn irq_timing(&self) -> u32 {
        self.irq_snapshot.min_fifo << 24 | self.irq_snapshot.peak_ticks
    }

    pub(super) fn wire_frames(&self) -> u64 {
        #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
        if matches!(self.dma, Transport::Irq(_)) {
            // The open-rate check runs before any real PCM is staged.
            return u64::from(self.irq_snapshot.arms.saturating_sub(1)) * BLOCK_FRAMES as u64;
        }
        self.direct().counters().frames
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn halt_detail(&self) -> u32 {
        #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
        if let Transport::Irq(irq) = &self.dma {
            return irq.halt_detail();
        }
        self.direct().halt_detail()
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn service_fault_silence(&mut self) -> bool {
        #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
        if let Transport::Irq(irq) = &mut self.dma {
            return irq.fault_zeros();
        }
        self.direct_mut().service_fault_silence()
    }

    #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
    pub(super) fn disarm(&mut self) {
        if let Transport::Irq(irq) = &mut self.dma {
            irq.disarm();
        }
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn abort(&mut self) -> Result<bool, Error> {
        #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
        if let Transport::Irq(irq) = &mut self.dma {
            return irq.abort();
        }
        self.direct_mut().abort()
    }

    pub(super) fn frames(&self) -> u32 {
        self.completed
    }

    pub(super) fn silence(&mut self) -> Result<(), u8> {
        #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
        if let Transport::Irq(irq) = &mut self.dma {
            irq.producer.permit_silence(true);
            return self.irq_tick();
        }
        if self.state() != State::Running {
            return Err(24);
        }
        let count = self.direct_mut().enqueue_silence();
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
        #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
        let eof = if matches!(self.dma, Transport::Irq(_)) {
            let mut pending = false;
            client.poll_pcm(|pcm| {
                pending = true;
                self.push_pcm(pcm)
            });
            // End may be visible while either mailbox slot still holds PCM.
            eof && !pending
        } else {
            client.poll_pcm(|pcm| self.push_pcm(pcm));
            eof
        };
        #[cfg(all(
            feature = "live-native-full",
            not(all(feature = "audio-engine-irq", target_arch = "arm"))
        ))]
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
        #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
        if let Transport::Irq(irq) = &mut self.dma {
            irq.producer.permit_silence(false);
            let final_block = eof && self.reserve.free() == RESERVE_FRAMES;
            if self.filled != 0 && (self.filled == BLOCK_FRAMES || final_block) {
                let count = irq
                    .producer
                    .refill(&self.staged[..self.filled], final_block);
                self.filled -= count;
            }
            if final_block && self.filled == 0 {
                self.source_drained |= irq.producer.finish();
            }
            self.irq_tick()?;
            return Ok(self.source_drained && self.irq_snapshot.eof_drained);
        }
        let exhausted = eof && self.filled < BLOCK_FRAMES && pcm.is_empty();
        if self.filled == BLOCK_FRAMES || (exhausted && self.filled != 0) {
            let staged = &self.staged[..self.filled];
            #[cfg(not(all(feature = "audio-engine-irq", target_arch = "arm")))]
            let Transport::Direct(dma) = &mut self.dma;
            #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
            let Transport::Direct(dma) = &mut self.dma else {
                unreachable!();
            };
            let count = dma.refill_slots(|block| {
                block[..staged.len()].copy_from_slice(staged);
                staged.len()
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
        #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
        if matches!(self.dma, Transport::Irq(_)) {
            return self.irq_snapshot.idle_retired;
        }
        self.real[0].is_none() && self.wire_frames() >= self.last_pcm_end + BLOCK_FRAMES as u64
    }

    #[cfg(all(feature = "audio-engine-irq", target_arch = "arm"))]
    fn irq_tick(&mut self) -> Result<(), u8> {
        let Transport::Irq(irq) = &mut self.dma else {
            unreachable!()
        };
        match irq.service() {
            Ok(snapshot) => {
                self.irq_snapshot = snapshot;
                self.completed = snapshot.retired;
                self.submissions = snapshot.arms;
                Ok(())
            }
            Err(code) => {
                self.error = code;
                Err(24)
            }
        }
    }

    fn tick(&mut self) -> Result<(), u8> {
        let result = self.direct_mut().service_latched();
        let completed = self.wire_frames();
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
