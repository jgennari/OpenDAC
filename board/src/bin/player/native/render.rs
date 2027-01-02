//! Assemble validated PCM chunks into native-rate DMA blocks. Explicit
//! silence keeps the serializer running across codec setup and teardown.

use super::{Dma, RESERVE_FRAMES, Reserve, ring::Ring};
#[cfg(target_arch = "arm")]
use opendac_board::i2s::dma::Error;
use opendac_board::{
    decode_core::{Client, PCM_FRAMES},
    i2s::dma::{BLOCK_FRAMES, Progress, State},
    native_pipeline::Staging,
};

#[path = "peq.rs"]
mod peq;
pub(crate) use peq::Peq;
#[cfg(target_arch = "arm")]
pub use peq::{PeqMode, PeqRequest, PeqStatus};

#[derive(Clone, Copy)]
struct Marker {
    end: u64,
    frames: u32,
}

enum Transport {
    Direct(Dma),
    #[cfg(target_arch = "arm")]
    Irq(super::irq::Stream),
}

pub(super) struct Render {
    dma: Transport,
    #[cfg(target_arch = "arm")]
    irq_snapshot: opendac_board::i2s::dma::chain::rolling::Snapshot,
    staged: &'static mut Staging,
    filled: usize,
    reserve: Option<Ring<'static, RESERVE_FRAMES>>,
    buffered: bool,
    pub(super) submissions: u32,
    pub(super) error: u32,
    enqueued: u64,
    real: [Option<Marker>; 2],
    pub(super) accepted: u32,
    completed: u32,
    heard_pcm: bool,
    #[cfg(target_arch = "arm")]
    source_peaks: [u16; 2],
    last_pcm_end: u64,
    source_drained: bool,
    #[cfg(target_arch = "arm")]
    pub(super) peq: &'static mut Peq,
    #[cfg(not(target_arch = "arm"))]
    pub(super) peq: Peq,
}

impl Render {
    pub(super) fn new(
        mut dma: Dma,
        staged: &'static mut Staging,
        reserve: &'static mut Reserve,
        #[cfg(target_arch = "arm")] peq: &'static mut Peq,
    ) -> Self {
        dma.start();
        Self::init(
            Transport::Direct(dma),
            staged,
            Some(Ring::new(reserve)),
            #[cfg(target_arch = "arm")]
            peq,
        )
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn new_linked(
        irq: super::irq::Stream,
        staged: &'static mut Staging,
        reserve: &'static mut Reserve,
        peq: &'static mut Peq,
    ) -> Self {
        Self::init(Transport::Irq(irq), staged, Some(Ring::new(reserve)), peq)
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn new_tools(
        irq: super::irq::Stream,
        staged: &'static mut Staging,
        peq: &'static mut Peq,
    ) -> Self {
        Self::init(Transport::Irq(irq), staged, None, peq)
    }

    fn init(
        dma: Transport,
        staged: &'static mut Staging,
        reserve: Option<Ring<'static, RESERVE_FRAMES>>,
        #[cfg(target_arch = "arm")] peq: &'static mut Peq,
    ) -> Self {
        Self {
            dma,
            #[cfg(target_arch = "arm")]
            irq_snapshot: Default::default(),
            staged,
            filled: 0,
            reserve,
            buffered: false,
            submissions: 0,
            error: 0,
            enqueued: 0,
            real: [None; 2],
            accepted: 0,
            completed: 0,
            heard_pcm: false,
            #[cfg(target_arch = "arm")]
            source_peaks: [0; 2],
            last_pcm_end: 0,
            source_drained: false,
            #[cfg(target_arch = "arm")]
            peq,
            #[cfg(not(target_arch = "arm"))]
            peq: Peq::new(),
        }
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn can_chain(&self) -> bool {
        match &self.dma {
            // Leave half a 10 ms block for CAL reset and startup when the
            // foreground must also rearm DMA.
            Transport::Direct(dma) => dma.block_age_us(super::now_us()) < 5000,
            // The IRQ keeps rearming queued audio through the worker handoff.
            Transport::Irq(_) => true,
        }
    }

    pub(super) fn direct(&self) -> &Dma {
        match &self.dma {
            Transport::Direct(dma) => dma,
            #[cfg(target_arch = "arm")]
            Transport::Irq(_) => unreachable!(),
        }
    }

    fn direct_mut(&mut self) -> &mut Dma {
        match &mut self.dma {
            Transport::Direct(dma) => dma,
            #[cfg(target_arch = "arm")]
            Transport::Irq(_) => unreachable!(),
        }
    }

    pub(super) fn state(&self) -> State {
        #[cfg(target_arch = "arm")]
        if let Transport::Irq(irq) = &self.dma {
            return irq.state();
        }
        self.direct().state()
    }

    pub(super) fn underflows(&self) -> u32 {
        #[cfg(target_arch = "arm")]
        if matches!(self.dma, Transport::Irq(_)) {
            use opendac_board::i2s::dma::chain::rolling::Fault;
            return u32::from(
                self.error == Fault::Starved as u32 || self.error == Error::Underrun as u32 + 1,
            );
        }
        self.direct().counters().underflows
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn irq_timing(&self) -> u32 {
        self.irq_snapshot.min_fifo << 24 | self.irq_snapshot.peak_ticks
    }

    pub(super) fn wire_frames(&self) -> u64 {
        #[cfg(target_arch = "arm")]
        if matches!(self.dma, Transport::Irq(_)) {
            // The open-rate check runs before any real PCM is staged.
            return u64::from(self.irq_snapshot.arms.saturating_sub(1)) * BLOCK_FRAMES as u64;
        }
        self.direct().counters().frames
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn halt_detail(&self) -> u32 {
        #[cfg(target_arch = "arm")]
        if let Transport::Irq(irq) = &self.dma {
            return irq.halt_detail();
        }
        self.direct().halt_detail()
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn service_fault_silence(&mut self) -> bool {
        #[cfg(target_arch = "arm")]
        if let Transport::Irq(irq) = &mut self.dma {
            return irq.fault_zeros();
        }
        self.direct_mut().service_fault_silence()
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn disarm(&mut self) {
        if let Transport::Irq(irq) = &mut self.dma {
            irq.disarm();
        }
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn abort(&mut self) -> Result<bool, Error> {
        #[cfg(target_arch = "arm")]
        if let Transport::Irq(irq) = &mut self.dma {
            return irq.abort();
        }
        self.direct_mut().abort()
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn take_peaks(&mut self) -> [u16; 2] {
        #[cfg(target_arch = "arm")]
        return core::mem::take(&mut self.source_peaks);
        #[cfg(not(target_arch = "arm"))]
        self.reserve.as_mut().map_or([0; 2], Ring::take_peaks)
    }

    pub(super) fn frames(&self) -> u32 {
        self.completed
    }

    pub(super) fn peq_playback(&self, active: bool) -> (u32, bool, u32) {
        // Both counters span the render session, including worker handoffs.
        let retired = self.completed;
        (
            retired,
            active && self.buffered && self.heard_pcm,
            self.accepted.saturating_sub(retired),
        )
    }

    #[cfg(target_arch = "arm")]
    #[inline(never)]
    pub(super) fn publish_peq_playback(&self, client: &mut Client<'_>, active: bool) {
        let (retired, active, queued) = self.peq_playback(active);
        client.set_peq_playback(retired, active, queued);
    }

    pub(super) fn silence(&mut self) -> Result<(), u8> {
        self.heard_pcm = false;
        #[cfg(target_arch = "arm")]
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

    pub(super) fn receive(&mut self, client: &mut Client<'_>, eof: bool) -> bool {
        #[cfg(target_arch = "arm")]
        let linked = matches!(self.dma, Transport::Irq(_));
        let mut pending = false;
        let mut offer = |pcm: &[[i32; 2]], info: opendac_board::decode_core::peq::PcmInfo| {
            pending = true;
            if !self.push_pcm(pcm) {
                return false;
            }
            #[cfg(target_arch = "arm")]
            for (peak, measured) in self.source_peaks.iter_mut().zip(info.peaks) {
                *peak = (*peak).max(measured);
            }
            self.peq.receive(info, self.accepted, pcm.len());
            true
        };
        let accepted = client.poll_pcm_peq(&mut offer);
        // End may be visible while either mailbox slot still holds PCM.
        #[cfg(target_arch = "arm")]
        if linked && accepted {
            client.poll_pcm_peq(&mut offer);
        }
        let _ = accepted;
        eof && !pending
    }

    fn record_pcm_service(
        &mut self,
        eof: bool,
        result: Result<(), u8>,
        profile: &mut [u16; 2],
    ) -> Result<(), u8> {
        let [reserve, misses] = profile;
        if !eof {
            const _: () = assert!(RESERVE_FRAMES + BLOCK_FRAMES < u16::MAX as usize);
            let frames =
                (RESERVE_FRAMES - self.reserve.as_ref().unwrap().free() + self.filled) as u16;
            *reserve = (*reserve).min(frames);
            self.peq.sample_published(self.completed);
        }
        if *misses == u16::MAX {
            *misses = 0;
        }
        #[cfg(target_arch = "arm")]
        if result.is_err() && (self.underflows() != 0 || self.error == Error::Deadline as u32 + 1) {
            *misses = 1;
        }
        result
    }

    pub(super) fn has_pcm(&self) -> bool {
        self.filled != 0
            || self
                .reserve
                .as_ref()
                .is_some_and(|ring| ring.free() != RESERVE_FRAMES)
    }

    /// Keep the ring and staged PCM untouched until verified unmute. Wait
    /// for an idle block so a quick resume cannot expose the old DMA tail.
    pub(super) fn unmute(
        &mut self,
        eof: bool,
        apply: impl FnOnce(&mut dyn FnMut() -> Result<(), u8>) -> Result<(), u8>,
    ) -> Result<bool, u8> {
        self.silence()?;
        if !self.buffer(eof) || !self.tail_complete() {
            return Ok(false);
        }
        #[cfg(target_arch = "arm")]
        let mut serviced_at = super::timing::ticks();
        apply(&mut || {
            #[cfg(target_arch = "arm")]
            {
                let now = super::timing::ticks();
                if super::timing::elapsed_ticks(serviced_at, now) < 100 * 48 {
                    return Ok(());
                }
                serviced_at = now;
            }
            self.silence()
        })?;
        Ok(true)
    }

    fn buffer(&mut self, eof: bool) -> bool {
        // Between validated FLAC frames the decoder can publish nothing.
        // Start or resume with nearly a full ring (short files use EOF).
        self.buffered |= eof || self.reserve.as_ref().unwrap().free() < PCM_FRAMES;
        self.buffered
    }

    pub(super) fn push_pcm(&mut self, pcm: &[[i32; 2]]) -> bool {
        if !self.reserve.as_mut().is_some_and(|ring| ring.push(pcm)) {
            return false;
        }
        self.accepted = self.accepted.saturating_add(pcm.len() as u32);
        true
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn browse_reserve(&self) -> bool {
        self.reserve
            .as_ref()
            .is_some_and(|ring| ring.free() <= RESERVE_FRAMES / 2)
    }

    pub(super) fn refresh_reserve(&self) -> bool {
        self.reserve
            .as_ref()
            .is_some_and(|ring| RESERVE_FRAMES - ring.free() >= 2 * BLOCK_FRAMES)
    }

    #[inline(never)]
    pub(super) fn service_pcm(
        &mut self,
        eof: bool,
        paused: bool,
        profile: &mut [u16; 2],
    ) -> Result<bool, u8> {
        let start = peq::ticks();
        let result = self.service_pcm_inner(eof, paused, profile);
        self.peq.peak_service = self.peq.peak_service.max(peq::elapsed_ticks(start));
        result
    }

    fn service_pcm_inner(
        &mut self,
        eof: bool,
        paused: bool,
        profile: &mut [u16; 2],
    ) -> Result<bool, u8> {
        if paused && !self.source_drained {
            self.buffered = false;
            return self.silence().map(|_| false);
        }
        if !self.buffer(eof) {
            return self.silence().map(|_| false);
        }

        // Direct DMA must rearm within the residual FIFO time even just
        // after a codec transfer. Bound unpacking and stereo peak work
        // between polls. IRQ playback has a separate refill path.
        let limit = match self.dma {
            Transport::Direct(_) => PCM_FRAMES.min(64),
            #[cfg(target_arch = "arm")]
            Transport::Irq(_) => PCM_FRAMES,
        };
        let old_filled = self.filled;
        let limit = limit.min(BLOCK_FRAMES - old_filled);
        let reserve = self.reserve.as_mut().unwrap();
        let count = reserve.pop(&mut self.staged[old_filled..][..limit]);
        self.filled += count;
        if count != 0 {
            self.peq.stage(count, old_filled == 0);
        }
        #[cfg(target_arch = "arm")]
        if let Transport::Irq(irq) = &mut self.dma {
            irq.producer.permit_silence(false);
            let remaining = RESERVE_FRAMES - reserve.free();
            let final_block = eof && remaining == 0;
            if !irq.producer.available() {
                self.peq.unavailable = self.peq.unavailable.saturating_add(1);
            }
            if self.filled != 0 && (self.filled == BLOCK_FRAMES || final_block) {
                self.peq.complete();
                // Free credits against the current IRQ snapshot. A bank may
                // retire and regain producer credit between foreground polls.
                self.peq.retire(irq.producer.snapshot().retired);
                let count = irq.producer.refill_with_reserve(
                    &self.staged[..self.filled],
                    final_block,
                    remaining,
                );
                if count != 0 {
                    self.peq.accept(count);
                    self.peq.linked_blocks += 1;
                    // Match rolling::Producer::refill_with_reserve's bank
                    // handoff. A private block is not yet visible to DMA.
                    if final_block || self.peq.linked_blocks == 3 || remaining < BLOCK_FRAMES {
                        self.peq.publish();
                        self.peq.linked_blocks = 0;
                    }
                    self.filled = 0;
                } else {
                    self.peq.blocked();
                }
            }
            if final_block && self.filled == 0 {
                self.source_drained |= irq.producer.finish();
                if self.source_drained && self.peq.linked_blocks != 0 {
                    self.peq.publish();
                    self.peq.linked_blocks = 0;
                }
            }
            let result = self.irq_tick();
            self.record_pcm_service(eof, result, profile)?;
            self.heard_pcm = !self.irq_snapshot.idle_retired;
            return Ok(self.source_drained && self.irq_snapshot.eof_drained);
        }
        let exhausted = eof && self.filled < BLOCK_FRAMES && count == 0;
        if self.filled == BLOCK_FRAMES || (exhausted && self.filled != 0) {
            self.peq.complete();
            let staged = &self.staged[..self.filled];
            #[cfg(not(target_arch = "arm"))]
            let Transport::Direct(dma) = &mut self.dma;
            #[cfg(target_arch = "arm")]
            let Transport::Direct(dma) = &mut self.dma else {
                unreachable!();
            };
            let count = dma.refill_slots(|block| {
                block[..staged.len()].copy_from_slice(staged);
                staged.len()
            });
            if count != 0 {
                self.peq.accept(count);
                self.peq.publish();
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
            } else {
                self.peq.blocked();
                self.peq.unavailable = self.peq.unavailable.saturating_add(1);
            }
        }
        self.source_drained |= exhausted && self.filled == 0;
        if self.source_drained || !self.heard_pcm {
            self.silence()?;
        } else {
            let result = self.tick();
            self.record_pcm_service(eof, result, profile)?;
        }
        // The DMAC advances a block before its residual FIFO words have
        // been serialized. Close only after a following service boundary
        // confirms a complete zero block passed those residual words.
        Ok(self.source_drained && self.real[0].is_none() && self.tail_complete())
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn service_tool(
        &mut self,
        generator: &mut opendac::signal::Live,
        desired: opendac::signal::Signal,
        paused: bool,
        stop: bool,
        capture: &mut dyn FnMut(),
    ) -> Result<bool, u8> {
        let Transport::Irq(irq) = &mut self.dma else {
            unreachable!()
        };
        // Panel and codec transfers also reach this path between refills.
        capture();
        if irq.producer.available() {
            let (count, eof) =
                generator.render_serviced(desired, paused, stop, self.staged, capture);
            irq.producer.refill_live(self.staged, count, eof);
            self.source_drained = eof;
        }
        irq.producer.permit_silence(false);
        self.irq_tick()?;
        Ok(self.source_drained && self.irq_snapshot.eof_drained)
    }

    pub(super) fn tail_complete(&self) -> bool {
        #[cfg(target_arch = "arm")]
        if matches!(self.dma, Transport::Irq(_)) {
            return self.irq_snapshot.idle_retired;
        }
        self.real[0].is_none() && self.wire_frames() >= self.last_pcm_end + BLOCK_FRAMES as u64
    }

    #[cfg(target_arch = "arm")]
    fn irq_tick(&mut self) -> Result<(), u8> {
        let Transport::Irq(irq) = &mut self.dma else {
            unreachable!()
        };
        match irq.service() {
            Ok(snapshot) => {
                self.irq_snapshot = snapshot;
                self.completed = snapshot.retired;
                self.peq.retire(self.completed);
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
        let now = peq::now_us();
        if let Some(last) = self.peq.last_poll_us.replace(now) {
            self.peq.peak_poll_gap = self.peq.peak_poll_gap.max(now.wrapping_sub(last));
        }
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
            self.peq.retire(self.completed);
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
