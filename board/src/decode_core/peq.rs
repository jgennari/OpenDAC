//! Core A prepares commands. CAL owns the render state and fills metadata
//! before releasing each PCM slot. A new, reset-held reservation is a new
//! generation: neither commands nor slot metadata survive retirement.

use core::{
    cell::UnsafeCell,
    sync::atomic::{AtomicBool, Ordering},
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
        if self.over_budget && sections != 0 {
            self.fallback.get_or_insert(PeqMode::Skip);
        } else if fresh || recovering {
            self.engine.reset(&bank);
        } else {
            self.engine.configure_with_ceiling(&bank, &safety);
        }
        Ok(())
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
        self.engine.process(pcm);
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
        let transitioning = !self.engine.settled();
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
