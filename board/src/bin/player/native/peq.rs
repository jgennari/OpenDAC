//! Foreground PEQ state and the local playback acknowledgement boundary.
//!
//! Controller sequence:
//! 1. Read `Slot::native_peq_status()`. A nonzero `rate` identifies an open
//!    local track. Pass that rate to incremental DSP preparation.
//! 2. Submit `PeqRequest::from_prepared(prepared, rate, revision, mode,
//!    sections, effective_preamp, safety_preamp)` with
//!    `Slot::native_set_peq(request)`. Rate mismatches are rejected. Send
//!    unique nonzero revisions. The latest accepted edit wins at a fresh block.
//! 3. Poll `Slot::native_peq_status()` for the retired `revision`, `mode`,
//!    `sections` and measured `clips`. Until retirement retain the previous
//!    indication. A zero rate means there is no local PEQ session.
//!
//! A rate change/restart needs a fresh submission. Signal tools have no PEQ
//! session. Prepare a request before submitting it, outside DMA service.

use opendac::peq::dsp::{Engine, Prepared};

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PeqMode {
    #[default]
    Off,
    Wet,
    Dry,
    Skip,
    Error,
}

/// Prepare away from DMA service. The caller owns level-increase approval and
/// supplies any previously retained safety attenuation as `safety_preamp`.
#[derive(Clone, Copy)]
pub struct PeqRequest {
    rate: u32,
    revision: u32,
    mode: PeqMode,
    sections: u8,
    prepared: Prepared,
    safe: Prepared,
    neutral: bool,
}

impl PeqRequest {
    /// Use the bank produced by incremental preparation for this rate and
    /// the number of enabled nonzero-gain sections in the prepared profile.
    /// Preamp values are in tenths of a decibel. The controller must approve
    /// any level increase before it submits a request.
    pub fn from_prepared(
        prepared: &Prepared,
        rate: u32,
        revision: u32,
        mode: PeqMode,
        sections: u8,
        effective_preamp: i16,
        safety_preamp: i16,
    ) -> Option<Self> {
        if revision == 0
            || sections > 10
            || !(-240..=120).contains(&effective_preamp)
            || !(-240..=effective_preamp.min(0)).contains(&safety_preamp)
            || (mode != PeqMode::Wet && effective_preamp > 0)
        {
            return None;
        }
        let safe = Prepared::BYPASS.with_preamp(safety_preamp)?;
        let (prepared, sections) = match mode {
            PeqMode::Wet => (prepared.with_preamp(effective_preamp)?, sections),
            PeqMode::Off | PeqMode::Dry | PeqMode::Skip => {
                (Prepared::BYPASS.with_preamp(effective_preamp)?, 0)
            }
            PeqMode::Error => return None,
        };
        Some(Self {
            rate,
            revision,
            mode,
            sections,
            prepared,
            safe,
            neutral: sections == 0 && effective_preamp == 0,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PeqStatus {
    pub rate: u32,
    pub clips: u32,
    pub revision: u32,
    pub mode: PeqMode,
    pub sections: u8,
}

impl PeqRequest {
    fn status(&self) -> PeqStatus {
        PeqStatus {
            revision: self.revision,
            mode: self.mode,
            sections: self.sections,
            ..PeqStatus::default()
        }
    }

    fn fallback(&mut self, mode: PeqMode) {
        self.mode = mode;
        self.sections = 0;
        self.prepared = self.safe;
        self.neutral = self.safe == Prepared::BYPASS;
    }
}

#[derive(Clone, Copy, Default)]
struct Credit {
    end: u32,
    status: PeqStatus,
}

const CREDIT_SLOTS: usize = 6;

pub(crate) struct Peq {
    engine: Engine,
    next: Option<PeqRequest>,
    applied: PeqRequest,
    processed: u32,
    boundary: Option<u32>,
    block_ticks: u32,
    block_start: u32,
    bank_start: Option<u32>,
    blocked_at: Option<u32>,
    ready: PeqStatus,
    queued: PeqStatus,
    published: PeqStatus,
    retired: PeqStatus,
    credits: [Credit; CREDIT_SLOTS],
    credit_count: usize,
    accepted: u32,
    published_end: u32,
    min_published: u16,
    pub(super) peak_slice: u32,
    pub(super) peak_block: u32,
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
    reset: bool,
    slice_sections: u8,
    working: bool,
    fault: bool,
}

impl Peq {
    #[cfg(not(target_arch = "arm"))]
    pub(super) fn new() -> Self {
        let mut storage = core::mem::MaybeUninit::uninit();
        Self::init(&mut storage);
        // SAFETY: init wrote every field.
        #[expect(unsafe_code)]
        unsafe {
            storage.assume_init()
        }
    }

    #[inline(never)]
    pub(crate) fn init(storage: &mut core::mem::MaybeUninit<Self>) -> &mut Self {
        static ENGINE: Engine = Engine::new();
        let peq = storage.as_mut_ptr();
        // SAFETY: storage is aligned, uniquely borrowed and disjoint from
        // ENGINE. All fields are initialized by raw writes before borrowing.
        #[expect(unsafe_code)]
        unsafe {
            macro_rules! write_fields {
                ($ptr:ident, $ty:ident, [$($initialized:ident),*], {
                    $($(#[$attr:meta])* $field:ident = $value:expr),+ $(,)?
                }) => {
                    // Keep the field list exhaustive if either type changes.
                    let _ = |$ty {
                        $($initialized: _,)*
                        $($(#[$attr])* $field: _,)+
                    }| {};
                    $($(#[$attr])* core::ptr::addr_of_mut!((*$ptr).$field).write($value);)+
                };
            }

            // Copy directly from RX to avoid an Engine-sized stack temporary.
            core::ptr::copy_nonoverlapping(&ENGINE, core::ptr::addr_of_mut!((*peq).engine), 1);
            let applied = core::ptr::addr_of_mut!((*peq).applied);
            write_fields!(applied, PeqRequest, [], {
                rate = 0,
                revision = 0,
                mode = PeqMode::Off,
                sections = 0,
                prepared = Prepared::BYPASS,
                safe = Prepared::BYPASS,
                neutral = true,
            });

            let credits = core::ptr::addr_of_mut!((*peq).credits).cast::<Credit>();
            for index in 0..CREDIT_SLOTS {
                credits.add(index).write(Credit::default());
            }

            // Write small fields separately. None only needs its discriminant.
            let off = PeqStatus::default();
            write_fields!(peq, Peq, [engine, applied, credits], {
                next = None,
                processed = 0,
                boundary = None,
                block_ticks = 0,
                block_start = 0,
                bank_start = None,
                blocked_at = None,
                ready = off,
                queued = off,
                published = off,
                retired = off,
                credit_count = 0,
                accepted = 0,
                published_end = 0,
                min_published = u16::MAX,
                peak_slice = 0,
                peak_block = 0,
                peak_service = 0,
                peak_poll_gap = 0,
                peak_publish_us = 0,
                peak_blocked_us = 0,
                clips = 0,
                rails = 0,
                unavailable = 0,
                rate = 0,
                last_poll_us = None,
                reset = true,
                slice_sections = 0,
                working = false,
                fault = false,
                #[cfg(target_arch = "arm")]
                linked_blocks = 0,
            });
            storage.assume_init_mut()
        }
    }

    pub(crate) fn queue(&mut self, mut request: PeqRequest) -> bool {
        if self.rate == 0 || request.rate != self.rate {
            return false;
        }
        if self.rate >= 88_200 && request.sections != 0 {
            request.fallback(PeqMode::Skip);
        }
        if request.revision != self.applied.revision {
            self.next = Some(request);
        }
        true
    }

    pub(crate) fn can_chain(&self) -> bool {
        self.boundary.is_none_or(|at| at == self.processed)
    }

    pub(crate) fn boundary(&mut self, at: u32) {
        debug_assert!(self.can_chain());
        self.reset |= self.boundary == Some(self.processed);
        self.boundary = Some(at);
    }

    pub(super) fn limit(&self, at_start: bool, limit: usize) -> usize {
        // Budget the worst of the old and new cascades during a transition.
        let pending = if at_start {
            self.next.as_ref().map_or(0, |next| next.sections)
        } else {
            0
        };
        let sections = self.slice_sections.max(pending);
        let limit = match sections {
            0 => limit,
            1..=4 => limit.min(8),
            _ => limit.min(4),
        };
        self.boundary.map_or(limit, |at| {
            let remaining = at.saturating_sub(self.processed);
            if remaining == 0 {
                limit
            } else {
                limit.min(remaining as usize)
            }
        })
    }

    pub(super) fn process(&mut self, pcm: &mut [[u32; 2]], at_start: bool) {
        if at_start {
            self.block_start = now_us();
            self.block_ticks = 0;
            let mut configure = false;
            if let Some(next) = self.next.take() {
                self.applied = next;
                self.reset |= self.fault;
                configure = true;
                self.fault = false;
            } else if self.fault && self.applied.mode != PeqMode::Error {
                self.applied.fallback(PeqMode::Error);
                self.reset = true;
            }
            if self.applied.sections != 0 && self.over_budget() {
                self.applied.fallback(PeqMode::Skip);
                self.reset = true;
            }
            if configure && !self.reset {
                self.engine.configure(&self.applied.prepared);
            }
            self.slice_sections = self.slice_sections.max(self.applied.sections);
            self.working |= !self.applied.neutral;
        }
        if self.boundary == Some(self.processed) {
            self.boundary = None;
            self.reset = true;
        }
        if self.reset {
            if self.working {
                self.engine.reset(&self.applied.prepared);
            }
            self.reset = false;
            self.slice_sections = self.applied.sections;
            self.working = !self.applied.neutral;
        }

        self.processed = self.processed.saturating_add(pcm.len() as u32);
        if !self.working {
            return;
        }
        let before = ticks();
        // SAFETY: signed and unsigned 32-bit words have identical layouts and
        // all bit patterns are valid. The unique borrow spans only this slice.
        #[expect(unsafe_code)]
        let pcm = unsafe { &mut *(core::ptr::from_mut(pcm) as *mut [[i32; 2]]) };
        if self.fault && self.applied.mode != PeqMode::Error {
            pcm.fill([0; 2]);
        } else {
            self.engine.process(pcm);
            let clips = self.engine.take_clips();
            self.clips = self.clips.saturating_add(clips.output);
            self.rails = self.rails.saturating_add(clips.internal);
            if clips.internal != 0 {
                // Withhold the slice that hit an internal rail. Resume on
                // retained trim from silence at the next block boundary.
                self.fault = true;
                pcm.fill([0; 2]);
            }
        }
        if self.engine.settled() {
            self.slice_sections = self.applied.sections;
            self.working = !self.applied.neutral;
        }
        let elapsed = elapsed_ticks(before);
        self.peak_slice = self.peak_slice.max(elapsed);
        self.block_ticks = self.block_ticks.saturating_add(elapsed);
    }

    fn over_budget(&self) -> bool {
        // Reserve at least half the nominal block time for ring, SD, DMA
        // and control work. This is a fallback trigger, not qualification.
        self.rate != 0 && self.peak_block > (24_000_000 / self.rate) * 480
    }

    pub(super) fn complete(&mut self) {
        self.peak_block = self.peak_block.max(self.block_ticks);
        self.ready = if self.fault {
            PeqStatus {
                revision: self.applied.revision,
                mode: PeqMode::Error,
                sections: 0,
                ..PeqStatus::default()
            }
        } else if self.engine.settled() {
            self.applied.status()
        } else {
            self.queued
        };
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
                | u32::from(!self.engine.settled()) << 8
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
    use opendac::peq::builtin;

    const PCM: [u32; 2] = [0x3200_0000, 0xe100_0000];

    fn request(rate: u32, revision: u32, mode: PeqMode) -> PeqRequest {
        let profile = builtin(1);
        let prepared = Prepared::new(&profile, rate).unwrap();
        PeqRequest::from_prepared(&prepared, rate, revision, mode, 1, -30, -60).unwrap()
    }

    fn block(peq: &mut Peq, pcm: &mut [[u32; 2]]) {
        let mut offset = 0;
        while offset < pcm.len() {
            let len = peq.limit(offset == 0, pcm.len() - offset);
            peq.process(&mut pcm[offset..offset + len], offset == 0);
            offset += len;
        }
        peq.complete();
    }

    #[test]
    fn dry_revision_latches_at_block_start_and_reports_after_retirement() {
        let mut peq = Peq::new();
        peq.rate = 48_000;
        let mut first = [PCM; 480];
        peq.process(&mut first[..64], true);
        assert!(peq.queue(request(48_000, 1, PeqMode::Dry)));
        assert!(peq.queue(request(48_000, 2, PeqMode::Dry)));
        assert!(!peq.queue(request(96_000, 3, PeqMode::Wet)));
        peq.process(&mut first[64..], false);
        peq.complete();
        assert_eq!(first, [PCM; 480]);
        peq.accept(480);
        peq.publish();

        let mut next = [PCM; 480];
        block(&mut peq, &mut next);
        assert_ne!(next[479], PCM);
        peq.blocked();
        peq.complete();
        assert_eq!(peq.status().revision, 0);
        peq.accept(480);
        assert_eq!(peq.published.revision, 0);
        peq.publish();
        assert_eq!(peq.published.revision, 2);
        peq.retire(959);
        assert_eq!(peq.status().revision, 0);
        peq.retire(960);
        assert_eq!(peq.status().revision, 2);
        assert_eq!(peq.status().mode, PeqMode::Dry);
        let report = peq.report([320, 0], 0);
        assert_eq!(&report[..4], &[48_000, 2, 2, 2]);
    }

    #[test]
    fn high_rate_keeps_safe_trim_and_reports_skip() {
        let mut peq = Peq::new();
        peq.rate = 96_000;
        assert!(peq.queue(request(96_000, 7, PeqMode::Wet)));
        let mut pcm = [PCM; 480];
        block(&mut peq, &mut pcm);
        peq.accept(480);
        peq.publish();
        peq.retire(480);
        assert_eq!(peq.status().mode, PeqMode::Skip);
        assert_eq!(peq.status().sections, 0);
        assert_eq!(peq.status().revision, 7);
        assert_eq!(peq.status().clips, 0);
        let reference = (f64::from(PCM[0]) * 10f64.powf(-6.0 / 20.0)).round() as i32;
        assert!((pcm[479][0] as i32 - reference).abs() <= 1);
    }

    #[test]
    fn gapless_history_resets_inside_a_block() {
        let mut peq = Peq::new();
        peq.rate = 48_000;
        let wet = request(48_000, 1, PeqMode::Wet);
        assert!(peq.queue(wet));
        let mut first = [PCM; 480];
        block(&mut peq, &mut first);
        peq.accept(480);
        peq.publish();
        peq.boundary(493);
        assert!(!peq.can_chain());

        let mut next = [PCM; 480];
        block(&mut peq, &mut next);
        assert!(peq.can_chain());
        let mut reference = Peq::new();
        reference.rate = 48_000;
        assert!(reference.queue(wet));
        let mut reset = [PCM; 467];
        block(&mut reference, &mut reset);
        assert_eq!(&next[13..], &reset);
    }
}
