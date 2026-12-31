//! Foreground PEQ control and DMA acknowledgement. Source samples have
//! already passed through CAL by the time they enter the reserve.

#[cfg(target_arch = "arm")]
use opendac_board::decode_core::Client;
pub use opendac_board::decode_core::peq::{PeqMode, PeqRequest, PeqStatus};
use opendac_board::{decode_core::peq::PcmInfo, i2s::dma::BLOCK_FRAMES};

#[derive(Clone, Copy, Default)]
struct Credit {
    end: u32,
    status: PeqStatus,
}

#[repr(align(8))]
pub(crate) struct Peq {
    next: Option<PeqRequest>,
    dispatched: Option<PeqRequest>,
    seed: bool,
    source: PeqStatus,
    fallback: PeqStatus,
    source_credits: [Credit; 4],
    source_count: usize,
    processed: u32,
    block_start: u32,
    bank_start: Option<u32>,
    blocked_at: Option<u32>,
    ready: PeqStatus,
    queued: PeqStatus,
    published: PeqStatus,
    retired: PeqStatus,
    credits: [Credit; 6],
    credit_count: usize,
    accepted: u32,
    published_end: u32,
    min_published: u16,
    peak_slice: u32,
    peak_block: u32,
    dsp_ticks: u32,
    pub(super) peak_service: u32,
    pub(super) peak_poll_gap: u32,
    peak_publish_us: u32,
    peak_blocked_us: u32,
    clips: u32,
    rails: u32,
    pub(super) unavailable: u32,
    pub(crate) rate: u32,
    pub(super) last_poll_us: Option<u32>,
    #[cfg(target_arch = "arm")]
    pub(super) linked_blocks: u8,
    transitioning: bool,
}

impl Peq {
    #[cfg(not(target_arch = "arm"))]
    pub(super) const fn new() -> Self {
        const OFF: PeqStatus = PeqStatus {
            rate: 0,
            clips: 0,
            revision: 0,
            mode: PeqMode::Off,
            sections: 0,
        };
        const EMPTY: Credit = Credit {
            end: 0,
            status: OFF,
        };
        Self {
            next: None,
            dispatched: None,
            seed: false,
            source: OFF,
            fallback: OFF,
            source_credits: [EMPTY; 4],
            source_count: 0,
            processed: 0,
            block_start: 0,
            bank_start: None,
            blocked_at: None,
            ready: OFF,
            queued: OFF,
            published: OFF,
            retired: OFF,
            credits: [EMPTY; 6],
            credit_count: 0,
            accepted: 0,
            published_end: 0,
            min_published: u16::MAX,
            peak_slice: 0,
            peak_block: 0,
            dsp_ticks: 0,
            peak_service: 0,
            peak_poll_gap: 0,
            peak_publish_us: 0,
            peak_blocked_us: 0,
            clips: 0,
            rails: 0,
            unavailable: 0,
            rate: 0,
            last_poll_us: None,
            #[cfg(target_arch = "arm")]
            linked_blocks: 0,
            transitioning: false,
        }
    }

    #[cfg(target_arch = "arm")]
    #[inline(never)]
    pub(crate) fn init(storage: &mut core::mem::MaybeUninit<Self>) -> &mut Self {
        // SAFETY: initialize the integer fields and Off-tagged PEQ status
        // words in place. Write each Option before forming a typed reference.
        #[expect(unsafe_code)]
        unsafe {
            let ptr = storage.as_mut_ptr();
            ptr.write_bytes(0, 1);
            (&raw mut (*ptr).next).write(None);
            (&raw mut (*ptr).dispatched).write(None);
            (&raw mut (*ptr).bank_start).write(None);
            (&raw mut (*ptr).blocked_at).write(None);
            (&raw mut (*ptr).last_poll_us).write(None);
            let peq = storage.assume_init_mut();
            peq.min_published = u16::MAX;
            peq
        }
    }

    pub(crate) fn queue(&mut self, request: PeqRequest) -> bool {
        if self.rate == 0 || request.rate() != self.rate {
            return false;
        }
        if self
            .dispatched
            .as_ref()
            .is_none_or(|sent| sent.revision() != request.revision())
        {
            self.next = Some(request);
        }
        true
    }

    pub(crate) fn restart(&mut self) {
        // The old worker has drained its mailbox. Reserve and staging still
        // hold pre-rendered samples with their original revision boundaries.
        // Seed the new worker with the last admitted bank and fresh history.
        self.seed = self.dispatched.is_some();
    }

    #[cfg(target_arch = "arm")]
    pub(crate) fn dispatch(&mut self, client: &mut Client<'_>) {
        self.dispatch_with(|request| client.submit_peq(request));
    }

    pub(super) fn dispatch_with(&mut self, submit: impl FnOnce(&PeqRequest) -> bool) {
        if self.seed {
            let sent = self.dispatched.as_ref().unwrap();
            let seed = sent.for_restart(self.fallback);
            self.seed = !submit(&seed);
            return;
        }
        // Limit in-flight edits to one until its settled boundary has crossed
        // staging. This bounds the reserve metadata independently of its PCM
        // capacity, and rapid UI edits coalesce in the pending command.
        if self
            .dispatched
            .as_ref()
            .is_none_or(|sent| sent.revision() == self.queued.revision)
            && let Some(next) = self.next.as_ref()
            && submit(next)
        {
            self.dispatched = self.next.take();
            self.transitioning = true;
        }
    }

    /// Capture metadata only after accepting PCM into reserve. The end
    /// boundary is conservative when the envelope settles mid-mailbox slot.
    pub(super) fn receive(&mut self, info: PcmInfo, end: u32, len: usize) {
        self.fallback = info.fallback;
        self.clips = self.clips.saturating_add(info.clips);
        self.rails = self.rails.saturating_add(info.rails);
        self.transitioning = info.transitioning
            || self
                .dispatched
                .as_ref()
                .is_some_and(|sent| sent.revision() != info.settled.revision);
        self.peak_slice = self.peak_slice.max(info.ticks);
        let before = end - len as u32;
        let first = (BLOCK_FRAMES as u32 - before % BLOCK_FRAMES as u32).min(len as u32);
        let ticks = info.ticks * first / len as u32;
        self.dsp_ticks = self.dsp_ticks.saturating_add(ticks);
        self.peak_block = self.peak_block.max(self.dsp_ticks);
        if (before + first).is_multiple_of(BLOCK_FRAMES as u32) {
            self.dsp_ticks = info.ticks - ticks;
            self.peak_block = self.peak_block.max(self.dsp_ticks);
        }
        if info.settled.revision != 0 && info.settled != self.source {
            self.source_credits[self.source_count] = Credit {
                end,
                status: info.settled,
            };
            self.source_count += 1;
            self.source = info.settled;
        }
    }

    pub(super) fn stage(&mut self, count: usize, at_start: bool) {
        if at_start {
            self.block_start = now_us();
        }
        self.processed = self.processed.saturating_add(count as u32);
    }

    pub(super) fn complete(&mut self) {
        while self.source_count != 0 && self.source_credits[0].end <= self.processed {
            self.ready = self.source_credits[0].status;
            self.source_credits.copy_within(1..self.source_count, 0);
            self.source_count -= 1;
        }
    }

    pub(super) fn blocked(&mut self) {
        if self.blocked_at.is_none() {
            self.blocked_at = Some(now_us());
        }
    }

    pub(super) fn accept(&mut self, count: usize) {
        let now = now_us();
        self.bank_start.get_or_insert(self.block_start);
        if let Some(at) = self.blocked_at.take() {
            self.peak_blocked_us = self.peak_blocked_us.max(now.wrapping_sub(at));
        }
        self.accepted = self.accepted.saturating_add(count as u32);
        if self.ready != self.queued {
            // At most six unretired blocks fit in the two linked banks.
            self.credits[self.credit_count] = Credit {
                end: self.accepted,
                status: self.ready,
            };
            self.credit_count += 1;
            self.queued = self.ready;
        }
    }

    pub(super) fn publish(&mut self) {
        if let Some(start) = self.bank_start.take() {
            self.peak_publish_us = self.peak_publish_us.max(now_us().wrapping_sub(start));
        }
        self.published_end = self.accepted;
        self.published = self.queued;
    }

    pub(super) fn retire(&mut self, frames: u32) {
        while self.credit_count != 0 && self.credits[0].end <= frames {
            self.retired = self.credits[0].status;
            self.credits.copy_within(1..self.credit_count, 0);
            self.credit_count -= 1;
        }
    }

    pub(super) fn sample_published(&mut self, retired: u32) {
        if retired != 0 {
            let remaining = self.published_end.saturating_sub(retired);
            self.min_published = self.min_published.min(remaining as u16);
        }
    }

    pub(crate) fn status(&self) -> PeqStatus {
        PeqStatus {
            rate: self.rate,
            clips: self.clips,
            ..self.retired
        }
    }

    pub(crate) fn report(&self, service: [u16; 2], underflows: u32) -> [u32; 14] {
        [
            self.rate,
            self.ready.revision,
            self.published.revision,
            self.retired.revision,
            u32::from(self.retired.sections) << 16
                | u32::from(self.transitioning) << 8
                | self.retired.mode as u32
                | (u32::from(self.min_published.min(0xfff)) << 20),
            self.peak_slice,
            self.peak_block,
            self.peak_service,
            self.peak_poll_gap,
            self.peak_publish_us,
            self.peak_blocked_us,
            self.clips,
            self.rails,
            u32::from(service[0])
                | u32::from(service[1].min(1)) << 16
                | underflows.min(0x7f) << 17
                | self.unavailable.min(0xff) << 24,
        ]
    }
}

pub(super) fn ticks() -> u32 {
    #[cfg(target_arch = "arm")]
    return super::super::timing::ticks();
    #[cfg(not(target_arch = "arm"))]
    0
}

pub(super) fn elapsed_ticks(before: u32) -> u32 {
    before.wrapping_sub(ticks()) & 0xff_ffff
}

pub(super) fn now_us() -> u32 {
    #[cfg(target_arch = "arm")]
    return super::super::timing::now_us();
    #[cfg(not(target_arch = "arm"))]
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use opendac::peq::dsp::Prepared;

    #[test]
    fn revision_boundaries_follow_reserve_staging_publication_and_retirement() {
        let mut peq = Peq::new();
        peq.rate = 48_000;
        let request = |revision| {
            PeqRequest::from_prepared(
                &Prepared::BYPASS,
                peq.rate,
                revision,
                PeqMode::Dry,
                0,
                -60,
                -80,
            )
            .unwrap()
        };
        let first = request(1);
        let latest = request(2);
        assert!(peq.queue(first));
        peq.dispatch_with(|request| request.revision() == 1);
        assert!(peq.queue(latest));
        peq.dispatch_with(|_| panic!("revision dispatched before staging credit"));

        let status = first.requested_status();
        peq.receive(
            PcmInfo {
                settled: status,
                ..PcmInfo::default()
            },
            500,
            128,
        );
        peq.restart();
        peq.dispatch_with(|seed| seed.revision() == 1);
        peq.stage(480, true);
        peq.complete();
        peq.accept(480);
        peq.publish();
        peq.retire(480);
        assert_eq!(peq.status().revision, 0);

        peq.stage(480, true);
        peq.complete();
        peq.accept(480);
        peq.dispatch_with(|request| request.revision() == 2);
        assert_eq!(&peq.report([0; 2], 0)[1..4], &[1, 0, 0]);
        peq.publish();
        assert_eq!(&peq.report([0; 2], 0)[1..4], &[1, 1, 0]);
        peq.retire(959);
        assert_eq!(peq.status().revision, 0);
        peq.retire(960);
        assert_eq!(peq.status().revision, 1);
        assert_eq!(peq.status().mode, PeqMode::Dry);
    }
}
