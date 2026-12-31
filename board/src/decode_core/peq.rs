//! Core A prepares commands. CAL owns the render state and fills metadata
//! before releasing each PCM slot. A new, reset-held reservation is a new
//! generation: neither commands nor slot metadata survive retirement.

use core::{
    cell::UnsafeCell,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};

#[cfg(any(test, target_arch = "arm"))]
use opendac::peq::dsp::Engine;
use opendac::peq::dsp::Prepared;

use super::PCM_SLOTS;
#[cfg(any(test, all(target_arch = "arm", not(feature = "split-player"))))]
use super::{Fault, Stereo};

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

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PeqStatus {
    pub rate: u32,
    pub clips: u32,
    pub revision: u32,
    pub mode: PeqMode,
    pub sections: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PeqRequest {
    version: u32,
    rate: u32,
    revision: u32,
    mode: u32,
    safe_trim: i32,
    bank: [i32; 62],
}

const _: () = assert!(size_of::<PeqRequest>() == 268);

impl PeqRequest {
    /// Preamp values are in tenths of a decibel. Only the controller can
    /// approve a level increase. CAL receives the fixed-point values.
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
            || !(-240..=120).contains(&effective_preamp)
            || !(-240..=effective_preamp.min(0)).contains(&safety_preamp)
            || (mode != PeqMode::Wet && effective_preamp > 0)
            || mode == PeqMode::Error
        {
            return None;
        }
        let bank = if mode == PeqMode::Wet {
            if prepared.render_sections() != sections {
                return None;
            }
            *prepared
        } else {
            Prepared::BYPASS
        };
        Some(Self {
            version: 1,
            rate,
            revision,
            mode: mode as u32,
            safe_trim: Prepared::BYPASS.with_preamp(safety_preamp)?.render_trim(),
            bank: bank.with_preamp(effective_preamp)?.render_words(),
        })
    }

    /// A gapless successor keeps a fallback already reported by CAL.
    pub fn for_restart(&self, status: PeqStatus) -> Self {
        let mut command = *self;
        if status.revision == self.revision && matches!(status.mode, PeqMode::Skip | PeqMode::Error)
        {
            command.mode = status.mode as u32;
            command.bank = Prepared::from_safety_trim(self.safe_trim)
                .unwrap_or(Prepared::BYPASS)
                .render_words();
        }
        command
    }

    /// Mode and section count requested by the producer. CAL reports the
    /// actual result (including timing and saturation fallback) separately.
    pub fn requested_status(&self) -> PeqStatus {
        PeqStatus {
            revision: self.revision,
            mode: self.mode().unwrap_or(PeqMode::Error),
            sections: self.bank[0] as u8,
            ..PeqStatus::default()
        }
    }

    fn mode(&self) -> Option<PeqMode> {
        Some(match self.mode {
            0 => PeqMode::Off,
            1 => PeqMode::Wet,
            2 => PeqMode::Dry,
            3 => PeqMode::Skip,
            4 => PeqMode::Error,
            _ => return None,
        })
    }

    pub const fn rate(&self) -> u32 {
        self.rate
    }

    pub const fn revision(&self) -> u32 {
        self.revision
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PcmInfo {
    pub settled: PeqStatus,
    pub fallback: PeqStatus,
    pub transitioning: bool,
    pub clips: u32,
    pub rails: u32,
    pub peaks: [u16; 2],
    /// 48 MHz-equivalent cycles, preserving the foreground report units.
    pub ticks: u32,
}

/// Stored separately from the codec ABI and legacy PCM mailbox layout.
#[repr(C)]
pub(super) struct Control {
    command_ready: AtomicBool,
    command: UnsafeCell<core::mem::MaybeUninit<PeqRequest>>,
    info: [UnsafeCell<PcmInfo>; PCM_SLOTS],
    playback: AtomicU32,
}

// SAFETY: one Client writes commands, CAL reads them, and the atomic flag
// transfers ownership in both directions. PCM ready flags protect info cells.
#[allow(unsafe_code)]
unsafe impl Sync for Control {}

impl Control {
    #[cfg(any(test, target_arch = "arm"))]
    pub(super) const fn new() -> Self {
        const EMPTY: PcmInfo = PcmInfo {
            settled: PeqStatus {
                rate: 0,
                clips: 0,
                revision: 0,
                mode: PeqMode::Off,
                sections: 0,
            },
            fallback: PeqStatus {
                rate: 0,
                clips: 0,
                revision: 0,
                mode: PeqMode::Off,
                sections: 0,
            },
            transitioning: false,
            clips: 0,
            rails: 0,
            peaks: [0; 2],
            ticks: 0,
        };
        Self {
            command_ready: AtomicBool::new(false),
            command: UnsafeCell::new(core::mem::MaybeUninit::uninit()),
            info: [const { UnsafeCell::new(EMPTY) }; PCM_SLOTS],
            playback: AtomicU32::new(0),
        }
    }

    pub(super) fn set_playback(&self, retired: u32, active: bool, queued: u32) {
        let previous = self.playback.load(Ordering::Relaxed);
        let mut epoch = previous & PLAYBACK_EPOCH;
        if active && previous & PLAYBACK_ACTIVE == 0 {
            epoch = epoch.wrapping_add(1 << 24) & PLAYBACK_EPOCH;
        }
        // A full decode burst and three DMA blocks can absorb scheduling
        // jitter without dropping the requested cascade.
        let safe = queued >= 4096 + 3 * crate::i2s::dma::BLOCK_FRAMES as u32;
        let next =
            epoch | (u32::from(safe) << 30) | (retired & RETIRED_MASK) | (u32::from(active) << 31);
        if next != previous {
            self.playback.store(next, Ordering::Relaxed);
        }
    }

    #[allow(unsafe_code)]
    pub(super) fn submit(&self, request: &PeqRequest) -> bool {
        if self.command_ready.load(Ordering::Acquire) {
            return false;
        }
        // SAFETY: the sole client owns the cell after acquiring false.
        unsafe { (*self.command.get()).write(*request) };
        self.command_ready.store(true, Ordering::Release);
        true
    }

    #[cfg(any(test, all(target_arch = "arm", not(feature = "split-player"))))]
    fn ready(&self) -> bool {
        self.command_ready.load(Ordering::Acquire)
    }

    #[allow(unsafe_code)]
    #[cfg(any(test, all(target_arch = "arm", not(feature = "split-player"))))]
    fn configure(&self, renderer: &mut Renderer) -> Result<(), Fault> {
        if !self.ready() {
            return Ok(());
        }
        // SAFETY: CAL owns the command until it releases false.
        let result = renderer.configure(unsafe { (*self.command.get()).assume_init_ref() });
        self.command_ready.store(false, Ordering::Release);
        result
    }

    /// The caller owns the corresponding PCM slot, acquired via its ready flag.
    #[allow(unsafe_code)]
    pub(super) unsafe fn info(&self, slot: usize) -> PcmInfo {
        unsafe { *self.info[slot].get() }
    }

    /// Called only by CAL while it owns the free PCM slot.
    #[cfg(any(test, all(target_arch = "arm", not(feature = "split-player"))))]
    #[allow(unsafe_code)]
    pub(super) unsafe fn publish(&self, slot: usize, info: PcmInfo) {
        unsafe { *self.info[slot].get() = info };
    }
}

// One atomic snapshot pairs the wrapping DMA count with its playback epoch.
// The epoch changes on resume even if CAL published no PCM while paused.
const RETIRED_MASK: u32 = 0x00ff_ffff;
const PLAYBACK_EPOCH: u32 = 0x3f00_0000;
#[cfg(any(test, all(target_arch = "arm", not(feature = "split-player"))))]
const SUPPLY_SAFE: u32 = 1 << 30;
const PLAYBACK_ACTIVE: u32 = 0x8000_0000;

#[cfg(any(test, target_arch = "arm"))]
#[cfg_attr(feature = "split-player", allow(dead_code))]
#[derive(Default)]
struct Supply {
    anchor: u32,
    frames: u16,
    deficit: u16,
    windows: u8,
    skipped: bool,
}

#[cfg(any(test, all(target_arch = "arm", not(feature = "split-player"))))]
impl Supply {
    fn observe(&mut self, playback: u32, frames: usize, boundary: impl FnOnce() -> bool) -> bool {
        const WINDOW: u16 = 4096;
        // Allow DMA's 480-frame reporting granularity and occasional input
        // stalls. Require a loss of two blocks over at least two windows.
        const LOSS: u16 = 2 * crate::i2s::dma::BLOCK_FRAMES as u16;

        if self.anchor == 0 || (self.anchor ^ playback) & (PLAYBACK_ACTIVE | PLAYBACK_EPOCH) != 0 {
            self.anchor = 0;
            self.frames = 0;
            self.deficit = 0;
            self.windows = 0;
            if playback & PLAYBACK_ACTIVE == 0 {
                return false;
            }
        }

        self.frames += frames as u16;
        if (self.anchor != 0 && self.frames < WINDOW) || !boundary() {
            return false;
        }

        let mut losing = false;
        if self.anchor != 0 {
            let retired = playback.wrapping_sub(self.anchor) & RETIRED_MASK;
            losing = retired > u32::from(self.frames);
            // Compare like phases of the producer burst. Time spent decoding,
            // filtering and waiting for reads all depletes the same PCM pool.
            self.deficit = (u32::from(self.deficit) + retired)
                .saturating_sub(u32::from(self.frames))
                .min(u32::from(u16::MAX)) as u16;
            self.windows = if self.deficit == 0 {
                0
            } else {
                self.windows.saturating_add(u8::from(losing))
            };
        }
        self.anchor = playback;
        self.frames = 0;
        losing && self.windows >= 2 && self.deficit >= LOSS && playback & SUPPLY_SAFE == 0
    }
}

#[cfg(any(test, target_arch = "arm"))]
#[cfg_attr(feature = "split-player", allow(dead_code))]
pub(super) struct Renderer {
    engine: Engine,
    rate: u32,
    safety: Prepared,
    applied: PeqStatus,
    settled: PeqStatus,
    fallback: Option<PeqMode>,
    over_budget: bool,
    supply: Supply,
}

#[cfg(any(test, all(target_arch = "arm", not(feature = "split-player"))))]
impl Renderer {
    pub(super) fn new(rate: u32) -> Self {
        Self {
            engine: Engine::new(),
            rate,
            safety: Prepared::BYPASS,
            applied: PeqStatus::default(),
            settled: PeqStatus::default(),
            fallback: None,
            over_budget: false,
            supply: Supply::default(),
        }
    }

    pub(super) fn can_decode(&self, control: &Control) -> bool {
        self.applied.revision != 0 || control.ready()
    }

    fn configure(&mut self, request: &PeqRequest) -> Result<(), Fault> {
        if request.version != 1 || request.rate != self.rate || request.revision == 0 {
            return Err(Fault::Protocol);
        }
        let mode = request.mode().ok_or(Fault::Protocol)?;
        let bank = Prepared::from_render_words(&request.bank).ok_or(Fault::Protocol)?;
        let safety = Prepared::from_safety_trim(request.safe_trim).ok_or(Fault::Protocol)?;
        let sections = bank.render_sections();
        if (mode != PeqMode::Wet
            && (sections != 0 || bank.render_trim() > Prepared::BYPASS.render_trim()))
            || bank.render_trim() < request.safe_trim
        {
            return Err(Fault::Protocol);
        }

        let fresh = self.applied.revision == 0;
        let interrupted = self.fallback.take().is_some();
        let recovering = self.applied.mode == PeqMode::Error || interrupted;
        self.applied = PeqStatus {
            revision: request.revision,
            mode,
            sections,
            ..PeqStatus::default()
        };
        self.safety = safety;
        if sections != 10 || self.applied.mode != PeqMode::Wet {
            self.supply.anchor = 0;
        }
        if (self.over_budget && sections != 0) || (self.supply.skipped && sections == 10) {
            self.fallback.get_or_insert(PeqMode::Skip);
        } else if fresh || recovering {
            self.engine.reset(&bank);
        } else {
            self.engine.configure_with_ceiling(&bank, &safety);
        }
        Ok(())
    }

    pub(super) fn account_pcm(
        &mut self,
        control: &Control,
        frames: usize,
        boundary: impl FnOnce() -> bool,
    ) {
        if matches!(self.rate, 88_200 | 96_000)
            && self.applied.sections == 10
            && self.applied.mode == PeqMode::Wet
            && self.fallback.is_none()
            && self
                .supply
                .observe(control.playback.load(Ordering::Relaxed), frames, boundary)
        {
            self.supply.skipped = true;
            self.fallback = Some(PeqMode::Skip);
        }
    }

    pub(super) fn process(
        &mut self,
        control: &Control,
        pcm: &mut [Stereo],
        ticks: impl Fn() -> u32,
    ) -> Result<PcmInfo, Fault> {
        let start = ticks();
        control.configure(self)?;
        if let Some(mode) = self.fallback.take() {
            self.applied.mode = mode;
            self.applied.sections = 0;
            self.engine.reset(&self.safety);
        }
        let mut peaks = [0; 2];
        for &[left, right] in pcm.iter() {
            peaks[0] = peaks[0].max(((left >> 16) as i16).unsigned_abs());
            peaks[1] = peaks[1].max(((right >> 16) as i16).unsigned_abs());
        }
        let transitioning = if self.supply.skipped && self.applied.mode == PeqMode::Skip {
            // This fallback happens midstream. Apply the static safety gain
            // immediately so we neither run more wet samples nor fade up
            // from silence as Engine::reset does at track startup.
            const UNITY: i32 = Prepared::BYPASS.render_trim();
            let trim = self.safety.render_trim();
            if trim != UNITY {
                for sample in pcm.iter_mut().flatten() {
                    let scaled = i64::from(*sample) * i64::from(trim) + i64::from(UNITY / 2);
                    *sample = (scaled >> UNITY.ilog2()) as i32;
                }
            }
            false
        } else {
            self.engine.process(pcm);
            !self.engine.settled()
        };
        let clips = self.engine.take_clips();
        let elapsed = start.wrapping_sub(ticks()) & 0xff_ffff;
        // Reserve a quarter of CAL time for decoding and mailbox service.
        // Ignore short EOF tails whose fixed costs cannot recur at this rate.
        if self.applied.sections != 0
            && pcm.len() >= 32
            && elapsed > (144_000_000 / self.rate) * pcm.len() as u32
        {
            self.over_budget = true;
            self.fallback = Some(PeqMode::Skip);
        }
        if clips.internal != 0 {
            pcm.fill([0; 2]);
            self.fallback = Some(PeqMode::Error);
            self.settled = PeqStatus {
                mode: PeqMode::Error,
                sections: 0,
                ..self.applied
            };
        } else if !transitioning {
            self.settled = self.applied;
        }
        let fallback = match self.fallback.unwrap_or(self.applied.mode) {
            mode @ (PeqMode::Skip | PeqMode::Error) => PeqStatus {
                mode,
                sections: 0,
                ..self.applied
            },
            _ => PeqStatus::default(),
        };
        Ok(PcmInfo {
            settled: self.settled,
            fallback,
            transitioning,
            clips: clips.output,
            rails: clips.internal,
            peaks,
            ticks: elapsed.div_ceil(4),
        })
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use core::cell::Cell;

    use opendac::peq::{builtin, dsp::Prepared};

    use super::*;
    use crate::decode_core::{DecodePoll, Decoder, Mailbox, PCM_FRAMES, Status, wav::Wav};

    const INPUT: Stereo = [0x1234_0000, -0x2345_0000];

    struct Signal;
    impl Decoder for Signal {
        fn poll(
            &mut self,
            _: impl FnMut(u32, &mut [u8]) -> Result<usize, Fault>,
            pcm: &mut [Stereo],
        ) -> Result<DecodePoll, Fault> {
            pcm.fill(INPUT);
            Ok(DecodePoll::Pcm(pcm.len()))
        }
    }

    fn wet(rate: u32) -> (PeqRequest, Prepared) {
        let mut profile = builtin(1);
        for band in &mut profile.bands {
            band.enabled = true;
            band.gain = 12;
        }
        let bank = Prepared::new(&profile, rate).unwrap();
        let request =
            PeqRequest::from_prepared(&bank, rate, 1, PeqMode::Wet, 10, -65, -90).unwrap();
        (request, bank.with_preamp(-65).unwrap())
    }

    #[test]
    fn every_rate_renders_exactly_once_and_restarts_history() {
        for rate in [44_100, 48_000, 88_200, 96_000] {
            let (request, bank) = wet(rate);
            let mut reference = Engine::new();
            reference.reset(&bank);
            let mut mailbox = Mailbox::new();
            for _ in 0..2 {
                let control = Control::new();
                let (mut client, mut worker) = mailbox.split(0);
                client.peq = Some(&control);
                let mut renderer = Renderer::new(rate);
                assert_eq!(
                    worker.poll_peq(&mut Signal, &control, &mut renderer, true, || 0),
                    Status::Running
                );
                assert!(!client.poll_pcm(|_| panic!("PCM published before priming")));
                assert!(client.submit_peq(&request));
                assert!(!client.submit_peq(&request));
                reference.reset(&bank);
                for i in 0..5 {
                    worker.poll_peq(&mut Signal, &control, &mut renderer, true, || 0);
                    assert!(!client.poll_pcm(|_| false));
                    let mut expected = [INPUT; PCM_FRAMES];
                    reference.process(&mut expected);
                    assert!(client.poll_pcm_peq(|pcm, info| {
                        assert_eq!(pcm, expected);
                        if i >= 1 {
                            assert_eq!(info.settled.revision, 1);
                            assert_eq!(info.settled.mode, PeqMode::Wet);
                            assert_eq!(info.settled.sections, 10);
                        }
                        true
                    }));
                }
                client.request_stop();
                assert_eq!(
                    worker.poll_peq(&mut Signal, &control, &mut renderer, true, || 0),
                    Status::Stopped
                );
            }
        }
    }

    #[test]
    fn measured_high_rate_overrun_falls_back_to_retained_trim() {
        let rate = 96_000;
        let (request, _) = wet(rate);
        let mut mailbox = Mailbox::new();
        let control = Control::new();
        let (mut client, mut worker) = mailbox.split(0);
        client.peq = Some(&control);
        let mut renderer = Renderer::new(rate);
        assert!(client.submit_peq(&request));
        let tick = Cell::new(900_000u32);
        worker.poll_peq(&mut Signal, &control, &mut renderer, true, || {
            let previous = tick.get();
            tick.set(previous.wrapping_sub(220_000));
            previous
        });
        assert!(client.poll_pcm(|_| true));
        let mut reference = Engine::new();
        reference.reset(&Prepared::BYPASS.with_preamp(-90).unwrap());
        for index in 0..3 {
            let mut expected = [INPUT; PCM_FRAMES];
            reference.process(&mut expected);
            worker.poll_peq(&mut Signal, &control, &mut renderer, true, || 0);
            assert!(client.poll_pcm_peq(|pcm, info| {
                assert_eq!(pcm, expected);
                if index != 0 {
                    assert_eq!(info.settled.mode, PeqMode::Skip);
                    assert_eq!(info.settled.revision, 1);
                    assert_eq!(info.settled.sections, 0);
                }
                true
            }));
        }
    }

    const BURST_FRAMES: usize = 4096;

    #[derive(Default)]
    struct BurstySignal {
        remaining: usize,
    }

    impl Decoder for BurstySignal {
        fn poll(
            &mut self,
            mut read: impl FnMut(u32, &mut [u8]) -> Result<usize, Fault>,
            pcm: &mut [Stereo],
        ) -> Result<DecodePoll, Fault> {
            if self.remaining == 0 {
                if read(0, &mut [0])? == 0 {
                    return Ok(DecodePoll::Pending);
                }
                self.remaining = BURST_FRAMES;
            }
            pcm.fill(INPUT);
            self.remaining -= pcm.len();
            Ok(DecodePoll::Pcm(pcm.len()))
        }

        fn at_pcm_boundary(&self) -> bool {
            self.remaining == 0
        }
    }

    #[test]
    fn sustained_total_deficit_switches_to_trimmed_skip_before_reserve_is_gone() {
        for rate in [48_000, 88_200, 96_000] {
            let (request, _) = wet(rate);
            let mut mailbox = Mailbox::new();
            let control = Control::new();
            let (mut client, mut worker) = mailbox.split(1);
            client.peq = Some(&control);
            let mut renderer = Renderer::new(rate);
            let mut signal = BurstySignal::default();
            let tick = Cell::new(0u32);
            // Under the DSP-only threshold at every rate. Retirement injected
            // during the input wait brings total demand above production.
            let ticks = || {
                let now = tick.get();
                tick.set(now.wrapping_sub(125_000));
                now
            };
            assert!(client.submit_peq(&request));
            let mut retired: u32 = 0x00ff_f000;
            let mut reserve = 0i32;
            let mut reference = Engine::new();
            reference.reset(&Prepared::BYPASS.with_preamp(-90).unwrap());
            // Warm the reference through the startup ramp. A running guard
            // must switch directly to the settled safety gain.
            reference.process(&mut [INPUT; BURST_FRAMES]);

            for (burst, demand) in [0, 0, 4800, 4800, 4800].into_iter().enumerate() {
                let active = burst >= 2;
                client.set_peq_playback(retired, active, reserve as u32);
                worker.poll_peq(&mut signal, &control, &mut renderer, true, ticks);
                assert!(!client.poll_pcm(|_| true));
                // Also take a worker poll while the input request is still open.
                retired += demand;
                reserve -= demand as i32;
                client.set_peq_playback(retired, active, reserve as u32);
                worker.poll_peq(&mut signal, &control, &mut renderer, true, ticks);
                assert!(client.poll_input(|_, _| Ok::<_, ()>(1)));

                for chunk in 1..=BURST_FRAMES / PCM_FRAMES {
                    if burst == 1 && chunk * PCM_FRAMES == BURST_FRAMES {
                        // Enable accounting after the playback reserve is primed.
                        client.set_peq_playback(retired, true, reserve as u32);
                    }
                    worker.poll_peq(&mut signal, &control, &mut renderer, true, ticks);
                    assert!(client.poll_pcm_peq(|pcm, info| {
                        let skipped = burst == 4 && rate >= 88_200;
                        if skipped {
                            let mut expected = [INPUT; PCM_FRAMES];
                            reference.process(&mut expected);
                            assert_eq!(pcm, expected);
                            assert_eq!(info.fallback.mode, PeqMode::Skip);
                            assert_eq!(info.settled, info.fallback);
                            assert_eq!(info.fallback.revision, 1);
                            assert_eq!(info.fallback.sections, 0);
                            assert_eq!(info.rails, 0);
                        } else {
                            assert_eq!(info.fallback, PeqStatus::default());
                            assert_ne!(pcm, [INPUT; PCM_FRAMES]);
                        }
                        true
                    }));
                    reserve += PCM_FRAMES as i32;
                }
                assert!(reserve > 0);
            }

            if rate >= 88_200 {
                assert!(client.submit_peq(&PeqRequest {
                    revision: 2,
                    ..request
                }));
                worker.poll_peq(&mut signal, &control, &mut renderer, true, ticks);
                assert!(client.poll_input(|_, _| Ok::<_, ()>(1)));
                worker.poll_peq(&mut signal, &control, &mut renderer, true, ticks);
                assert!(client.poll_pcm_peq(|pcm, info| {
                    let mut expected = [INPUT; PCM_FRAMES];
                    reference.process(&mut expected);
                    assert_eq!(pcm, expected);
                    assert_eq!(info.fallback.mode, PeqMode::Skip);
                    assert_eq!(info.fallback.revision, 2);
                    assert_eq!(info.fallback.sections, 0);
                    true
                }));
            }
        }
    }

    #[test]
    fn full_reserve_survives_dma_jitter_at_a_burst_boundary() {
        let mut supply = Supply::default();
        let mut playback = PLAYBACK_ACTIVE | SUPPLY_SAFE;
        for _ in 0..3 {
            assert!(!supply.observe(playback, BURST_FRAMES, || true));
            playback += 4800;
        }
        assert!(supply.observe(playback & !SUPPLY_SAFE, BURST_FRAMES, || true));
    }

    #[test]
    fn startup_pause_and_recovering_production_do_not_trigger_skip() {
        let mut supply = Supply::default();
        let mut retired = 100_000;
        for demand in [5760, 5760, 5760] {
            retired += demand;
            assert!(!supply.observe(retired, BURST_FRAMES, || true));
        }

        let playback = |retired, epoch: u32| PLAYBACK_ACTIVE | epoch << 24 | retired;
        assert!(!supply.observe(playback(retired, 1), BURST_FRAMES, || true));
        for demand in [3840, 4320, 3840, 4800, 3360, 5760, 4096] {
            retired += demand;
            assert!(!supply.observe(playback(retired, 1), BURST_FRAMES, || true));
        }
        // Playback resumed while CAL was backpressured. Old deficits cannot
        // carry across the epoch even when no inactive sample was observed.
        assert!(!supply.observe(playback(retired, 2), BURST_FRAMES, || true));
        for _ in 0..2 {
            retired += 4320;
            assert!(!supply.observe(playback(retired, 2), BURST_FRAMES, || true));
        }
    }

    #[test]
    fn wav_fragmented_reads_and_short_tail_are_exact_in_neutral_bypass() {
        const OFFSET: u32 = 45;
        const FRAMES: usize = PCM_FRAMES + 5;
        let control = Control::new();
        let mut mailbox = Mailbox::new();
        let end = OFFSET + FRAMES as u32 * 4;
        let (mut client, mut worker) = mailbox.split(end);
        client.peq = Some(&control);
        let mut staging = [0; PCM_FRAMES * 4];
        let mut wav = Wav::new(OFFSET, end, &mut staging);
        let mut renderer = Renderer::new(48_000);
        let request =
            PeqRequest::from_prepared(&Prepared::BYPASS, 48_000, 1, PeqMode::Off, 0, 0, 0).unwrap();
        assert!(client.submit_peq(&request));
        let bytes = [0x34, 0x12, 0xbb, 0xdc];
        let mut reads = 0;
        let mut accepted = 0;
        for _ in 0..100 {
            let status = worker.poll_peq(&mut wav, &control, &mut renderer, true, || 0);
            client.poll_input(|offset, dst| {
                let count = dst.len().min(53);
                assert_eq!(offset, OFFSET + reads);
                for byte in &mut dst[..count] {
                    *byte = bytes[reads as usize % 4];
                    reads += 1;
                }
                Ok::<_, ()>(count)
            });
            client.poll_pcm_peq(|pcm, info| {
                assert!(pcm.iter().all(|&frame| frame == INPUT));
                assert_eq!(pcm.len(), (FRAMES - accepted).min(PCM_FRAMES));
                assert_eq!(info.settled.revision, 1);
                accepted += pcm.len();
                true
            });
            if status.is_terminal() {
                assert_eq!(status, Status::End);
                assert_eq!(accepted, FRAMES);
                assert_eq!(reads, FRAMES as u32 * 4);
                return;
            }
        }
        panic!("WAV worker did not reach EOF");
    }

    #[test]
    fn converted_mp3_is_filtered_in_48k_frame_order() {
        use self::std::{boxed::Box, vec::Vec};
        use crate::decode_core::mp3::{CoreMp3, OutputPolicy};
        use crate::mp3::{Workspace, audio_start};

        let file = include_bytes!("../../tests/fixtures/mp3-mono.mp3");
        let size = file.len() as u32;
        let offset = audio_start(&file[..512], size).unwrap();
        let run = |request: Option<&PeqRequest>| {
            let mut arena = Box::new(Workspace::EMPTY);
            let mut decoder =
                CoreMp3::new(offset, size, 22_050, OutputPolicy::Convert48k, &mut arena).unwrap();
            let mut mailbox = Mailbox::new();
            let control = Control::new();
            let (mut client, mut worker) = mailbox.split(size);
            client.peq = Some(&control);
            let mut renderer = Renderer::new(decoder.output_hz());
            if let Some(request) = request {
                assert!(client.submit_peq(request));
            }
            let mut pcm = Vec::new();
            for _ in 0..20_000 {
                let status = worker.poll_peq(
                    &mut decoder,
                    &control,
                    &mut renderer,
                    request.is_some(),
                    || 0,
                );
                client.poll_input(|start, dst| {
                    let len = dst.len().min(31);
                    dst[..len].copy_from_slice(&file[start as usize..][..len]);
                    Ok::<_, ()>(len)
                });
                client.poll_pcm(|chunk| {
                    pcm.extend_from_slice(chunk);
                    true
                });
                if status.is_terminal() {
                    assert_eq!(status, Status::End);
                    return pcm;
                }
            }
            panic!("converted MP3 did not reach EOF");
        };
        let mut expected = run(None);
        assert_eq!(expected.len(), 10_032);
        let (request, bank) = wet(48_000);
        let mut reference = Engine::new();
        reference.reset(&bank);
        reference.process(&mut expected);
        assert_eq!(run(Some(&request)), expected);
    }

    #[test]
    fn startup_and_wet_change_never_pass_the_untrimmed_input() {
        let rate = 48_000;
        let control = Control::new();
        let mut renderer = Renderer::new(rate);
        let prime =
            PeqRequest::from_prepared(&Prepared::BYPASS, rate, 1, PeqMode::Dry, 0, -120, -120)
                .unwrap();
        let mut first = [INPUT; 256];
        assert!(control.submit(&prime));
        renderer.process(&control, &mut first, || 0).unwrap();
        assert!(first[0][0] < first[255][0]);
        assert!(first[255][0] < INPUT[0]);

        let (mut request, _) = wet(rate);
        request.revision = 2;
        request.safe_trim = Prepared::BYPASS.with_preamp(-180).unwrap().render_trim();
        assert!(control.submit(&request));
        let mut outgoing = [INPUT; 128];
        let info = renderer.process(&control, &mut outgoing, || 0).unwrap();
        assert_eq!(info.settled.revision, 1);
        assert!(info.transitioning);
        let ceiling = (i64::from(INPUT[0]) * i64::from(request.safe_trim)) >> 29;
        assert!(
            outgoing
                .iter()
                .all(|frame| i64::from(frame[0]) <= ceiling + 1)
        );
    }

    #[test]
    fn invalid_first_command_fails_closed_and_gated_worker_can_stop() {
        let mut mailbox = Mailbox::new();
        let control = Control::new();
        let (mut client, mut worker) = mailbox.split(0);
        client.peq = Some(&control);
        let mut renderer = Renderer::new(48_000);
        assert!(client.submit_peq(&wet(44_100).0));
        assert_eq!(
            worker.poll_peq(&mut Signal, &control, &mut renderer, true, || 0),
            Status::ProtocolFault
        );
        assert!(!client.poll_pcm(|_| panic!("invalid configuration leaked PCM")));

        let control = Control::new();
        let (mut client, mut worker) = mailbox.split(0);
        client.request_stop();
        assert_eq!(
            worker.poll_peq(&mut Signal, &control, &mut renderer, true, || 0),
            Status::Stopped
        );
    }
}
