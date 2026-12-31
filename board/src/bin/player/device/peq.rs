//! Foreground bridge from the shared Equalizer to native local playback.
//!
//! Call service in the idle menu, after native_start and before its first
//! native_service, and between render iterations. Observe it once at stop
//! (rate zero), including before another same-rate track starts. The first
//! service at a new rate queues retained trim before incremental design.
//! Rate zero also covers signal tools, which are outside the PEQ path.
//! Native revisions are unique across UI edits and renderer restarts. Native
//! reports retirement after ramps settle. UI Apply Once supplies a fixed
//! preamp in the profile, so only Auto recalculates attenuation here.

use crate::media::Slot;
use crate::native::{PeqMode, PeqRequest, PeqStatus};
use opendac::peq::{
    Profile,
    dsp::{Preparation, Prepared},
};
use opendac::ui::peq::{
    CurveRequest, EngineRequest, EngineState, Equalizer, Id, Policy, SignalState,
};

const IDLE_RATE: u32 = 48_000;
const CLIP_HOLD_US: u64 = 1_200_000;

pub(super) struct Preference {
    pub id: Id,
    pub profile: Profile,
    pub enabled: bool,
    pub policy: Policy,
}

#[derive(Default)]
pub(super) struct Update {
    pub dirty: bool,
    /// Stop native output if the opening renderer cannot accept retained trim.
    pub suspend: bool,
    pub preference: Option<Preference>,
}

#[derive(Clone, Copy)]
struct Plan {
    state: EngineState,
    mode: PeqMode,
    sections: u8,
    safety: i16,
}

struct Bank {
    profile: Profile,
    rate: u32,
    prepared: Prepared,
}

impl Bank {
    fn matches(&self, profile: &Profile, rate: u32) -> bool {
        self.rate == rate && self.profile.bands == profile.bands
    }
}

#[derive(Default)]
pub(super) struct PeqControl {
    wanted: Option<EngineRequest>,
    design: Option<Preparation>,
    bank: Option<Bank>,
    submitted: Option<(u32, Plan)>,
    sequence: u32,
    rate: u32,
    needs_prime: bool,
    // Both include accepted requests that may still be inside the DMA pipeline.
    trim: i16,
    ceiling: i16,
    clips: u32,
    clip_until: u64,
    curve: Option<Curve>,
    next_work: u64,
    curve_turn: bool,
}

impl PeqControl {
    pub(super) fn service(
        &mut self,
        slot: &mut Slot,
        eq: &mut Equalizer,
        now_us: u64,
        visible: bool,
    ) -> Update {
        let mut update = Update::default();
        let status = slot.native_peq_status();
        if self.rate != status.rate {
            self.rate = status.rate;
            self.reset_request();
            self.needs_prime = self.rate != 0;
        }
        if self.needs_prime {
            let trim = self.trim.min(self.ceiling).min(0);
            let mode = if self.wanted.is_some_and(|request| request.enabled) {
                PeqMode::Skip
            } else {
                PeqMode::Off
            };
            // This priming revision is never published as the UI edit.
            self.needs_prime = self
                .queue(slot, &Prepared::BYPASS, mode, 0, trim, trim)
                .is_none();
            if self.needs_prime && trim < 0 {
                update.suspend = true;
                return update;
            }
        }
        if let Some(request) = eq.take_engine_request() {
            if self
                .wanted
                .is_none_or(|prior| prior.profile.bands != request.profile.bands)
            {
                self.design = None;
            }
            self.wanted = Some(request);
            self.submitted = None;
            self.clips = 0;
            self.clip_until = 0;
        }
        if visible && let Some(request) = eq.take_curve_request() {
            self.curve = Curve::new(request, &self.bank);
        }

        // One expensive foreground step per active service window. Alternate
        // when both jobs are pending so rapid controls can still update graphs.
        if now_us >= self.next_work || self.rate == 0 {
            self.next_work = now_us.saturating_add(250);
            let idle = self.rate == 0;
            let draw =
                visible && self.curve.is_some() && (self.curve_turn || self.submitted.is_some());
            self.curve_turn = !self.curve_turn;
            if idle || !draw {
                for _ in 0..if idle { 32 } else { 1 } {
                    if !self.advance_engine(slot) {
                        break;
                    }
                }
            }
            if visible && (idle || draw) {
                for _ in 0..if idle { 16 } else { 1 } {
                    let Some(curve) = self.curve.as_mut() else {
                        break;
                    };
                    match curve.step(&self.bank) {
                        Some(false) => (),
                        Some(true) => {
                            update.dirty |=
                                eq.set_curve(curve.revision, curve.response, curve.centers);
                            self.curve = None;
                        }
                        None => self.curve = None,
                    }
                }
            }
        }
        self.publish(eq, status, now_us, &mut update);
        update
    }

    fn reset_request(&mut self) {
        self.design = None;
        self.submitted = None;
        self.clips = 0;
        self.clip_until = 0;
    }

    fn queue(
        &mut self,
        slot: &mut Slot,
        bank: &Prepared,
        mode: PeqMode,
        sections: u8,
        trim: i16,
        safety: i16,
    ) -> Option<u32> {
        self.sequence = self.sequence.wrapping_add(1).max(1);
        let request = PeqRequest::from_prepared(
            bank,
            self.rate,
            self.sequence,
            mode,
            sections,
            trim,
            safety,
        )?;
        slot.native_set_peq(request).then_some(self.sequence)
    }

    fn advance_engine(&mut self, slot: &mut Slot) -> bool {
        let Some(request) = self.wanted else {
            return false;
        };
        if self.submitted.is_some() {
            return false;
        }
        let rate = design_rate(self.rate);
        let prepared = if request.dry {
            // While comparing, edits affect only the draft and graph.
            Ok(Prepared::BYPASS)
        } else if let Some(bank) = self
            .bank
            .as_ref()
            .filter(|bank| bank.matches(&request.profile, rate))
        {
            Ok(bank.prepared)
        } else {
            let mut profile = request.profile;
            profile.preamp = 0;
            match self.design.as_mut() {
                Some(design) => match design.poll() {
                    Ok(None) => return true,
                    Ok(Some(prepared)) => {
                        self.bank = Some(Bank {
                            profile,
                            rate,
                            prepared,
                        });
                        Ok(prepared)
                    }
                    Err(_) => Err(()),
                },
                None => match Preparation::new(&profile, rate) {
                    Ok(design) => {
                        self.design = Some(design);
                        return true;
                    }
                    Err(_) => Err(()),
                },
            }
        };

        let (plan, ceiling) = plan(
            request,
            prepared.as_ref().ok(),
            self.rate,
            self.trim,
            self.ceiling,
        );
        let sequence = if self.rate == 0 {
            0
        } else {
            let bank = prepared.as_ref().unwrap_or(&Prepared::BYPASS);
            let Some(sequence) = self.queue(
                slot,
                bank,
                plan.mode,
                plan.sections,
                plan.state.trim,
                plan.safety,
            ) else {
                return false;
            };
            self.trim = plan.state.trim;
            self.ceiling = ceiling;
            sequence
        };
        self.design = None;
        self.submitted = Some((sequence, plan));
        // A stopped player can accept a confirmed setting for its next start.
        // Across a rate change the existing trim and ceiling remain in force.
        if self.rate == 0 && plan.state.signal != SignalState::Error {
            self.trim = plan.state.trim;
            self.ceiling = ceiling;
        }
        if let Some(wanted) = &mut self.wanted {
            wanted.allow_increase = false;
        }
        false
    }

    fn publish(&mut self, eq: &mut Equalizer, status: PeqStatus, now_us: u64, update: &mut Update) {
        let Some((sequence, plan)) = self.submitted else {
            return;
        };
        if status.revision != sequence {
            return;
        }
        let mut state = plan.state;
        if status.rate != 0 {
            match status.mode {
                PeqMode::Error | PeqMode::Skip if status.mode != plan.mode => {
                    state.signal = if status.mode == PeqMode::Error {
                        state.reason = b"DSP FAULT";
                        SignalState::Error
                    } else {
                        state.reason = b"PLAYBACK BUDGET";
                        SignalState::Skip
                    };
                    state.trim = plan.safety;
                    self.trim = self.trim.min(plan.safety);
                    self.ceiling = self.ceiling.min(plan.safety);
                }
                _ => (),
            }
        }
        if state.signal == SignalState::On && status.clips > self.clips {
            self.clip_until = now_us.saturating_add(CLIP_HOLD_US);
        }
        self.clips = status.clips;
        state.clip = state.signal == SignalState::On && now_us < self.clip_until;
        state.risk &= state.signal == SignalState::On;
        update.dirty |= eq.set_engine(state);
        if let Some(request) = &mut self.wanted
            && let Some(id) = request.preference.take()
            && state.signal != SignalState::Error
        {
            update.preference = Some(Preference {
                id,
                profile: request.profile,
                enabled: request.enabled,
                policy: request.policy,
            });
        }
    }
}

fn design_rate(rate: u32) -> u32 {
    if rate == 0 { IDLE_RATE } else { rate }
}

fn plan(
    request: EngineRequest,
    prepared: Option<&Prepared>,
    rate: u32,
    retained: i16,
    ceiling: i16,
) -> (Plan, i16) {
    let mut reason: &'static [u8] = b"";
    let headroom = prepared.filter(|_| !request.dry).map(Prepared::headroom);
    let required = headroom.map(|headroom| headroom.required_tenths);
    let sections = request
        .profile
        .bands
        .iter()
        .filter(|band| band.enabled && band.gain != 0)
        .count() as u8;
    let (mode, signal) = if !request.profile.valid(IDLE_RATE) {
        reason = b"INVALID PROFILE";
        (PeqMode::Skip, SignalState::Error)
    } else if request.enabled && !request.profile.valid(design_rate(rate)) {
        reason = b"INVALID AT RATE";
        (PeqMode::Skip, SignalState::Skip)
    } else if !request.enabled {
        (PeqMode::Off, SignalState::Off)
    } else if request.dry {
        (PeqMode::Dry, SignalState::Dry)
    } else if prepared.is_none() {
        reason = b"COEFFICIENT ERROR";
        (PeqMode::Skip, SignalState::Error)
    } else if required.is_some_and(|required| required > 240) && request.policy == Policy::Auto {
        reason = b"HEADROOM LIMIT";
        (PeqMode::Skip, SignalState::Skip)
    } else {
        (PeqMode::Wet, SignalState::On)
    };

    let requested = match mode {
        PeqMode::Wet if request.policy == Policy::Auto => {
            request.profile.preamp.min(-(required.unwrap_or(0) as i16))
        }
        PeqMode::Wet => request.profile.preamp,
        PeqMode::Dry => retained.min(0),
        PeqMode::Skip if reason == b"HEADROOM LIMIT" => -240,
        PeqMode::Skip => request.profile.preamp.clamp(-240, 0).min(retained),
        _ => 0,
    };
    // Bound both preamp and predicted filter gain until an explicit approval.
    // Dry and fault fallback retain the lower of the wet trim and unity.
    let peak = if mode == PeqMode::Wet {
        headroom.map_or(0, |h| ceil_tenths(h.peak_db).max(0))
    } else {
        0
    };
    let trim = if request.allow_increase && signal != SignalState::Error && mode != PeqMode::Dry {
        requested
    } else {
        requested.min(retained).min(ceiling - peak)
    };
    // A candidate requiring attenuation outside the engine range cannot
    // replace the current safe output. Use a trim-only error revision.
    let (mode, signal, trim) = if trim < -240 {
        reason = b"REDUCE BOOST";
        (
            PeqMode::Skip,
            SignalState::Error,
            retained.min(ceiling).min(0),
        )
    } else {
        (mode, signal, trim)
    };
    let bound = (if mode == PeqMode::Wet { peak } else { 0 }) + trim;
    let ceiling = if mode == PeqMode::Dry { ceiling } else { bound };
    let safety = trim.min(ceiling).min(0);
    let risk = mode == PeqMode::Wet && headroom.is_some_and(|h| h.net_db(trim) > 0.0);
    let signal = if rate == 0 && signal == SignalState::On {
        SignalState::Off
    } else {
        signal
    };
    (
        Plan {
            state: EngineState {
                revision: request.revision,
                signal,
                rate,
                trim,
                required,
                risk,
                clip: false,
                reason,
            },
            mode,
            sections: if mode == PeqMode::Wet { sections } else { 0 },
            safety,
        },
        ceiling,
    )
}

fn ceil_tenths(db: f64) -> i16 {
    let scaled = db * 10.0;
    let integral = scaled as i16;
    integral + i16::from(scaled > f64::from(integral))
}

// Logarithmic ratio for adjacent pixels and the half-pixel rounding boundary.
const COLUMN_RATIO: f64 = 1.057_767_560_283_175_8;
const HALF_COLUMN_RATIO: f64 = 1.028_478_274_093_904_2;

#[expect(
    clippy::large_enum_variant,
    reason = "the player has no heap and reuses this slot for either state"
)]
enum CurveBank {
    Pending,
    Designing(Preparation),
    Ready(Prepared),
}

struct Curve {
    revision: u32,
    profile: Profile,
    rate: u32,
    bank: CurveBank,
    response: [i16; 124],
    centers: [u8; 10],
    frequencies: [u16; 10],
    column: usize,
    hz: f64,
}

impl Curve {
    fn new(request: CurveRequest, bank: &Option<Bank>) -> Option<Self> {
        let rate = design_rate(request.rate);
        let mut profile = request.profile;
        profile.preamp = 0;
        if !profile.valid(rate) {
            return None;
        }
        let bank = match request.band_only {
            Some(index) => {
                let mut band = *profile.bands.get(usize::from(index))?;
                band.enabled = true;
                profile = Profile::FLAT;
                profile.bands[0] = band;
                None
            }
            None => bank
                .as_ref()
                .filter(|bank| bank.matches(&profile, rate))
                .map(|bank| bank.prepared),
        };
        Some(Self {
            revision: request.revision,
            profile,
            rate,
            bank: bank.map_or(CurveBank::Pending, CurveBank::Ready),
            response: [0; 124],
            centers: [125; 10],
            frequencies: request.profile.bands.map(|band| band.hz),
            column: 0,
            hz: 20.0,
        })
    }

    fn step(&mut self, engine_bank: &Option<Bank>) -> Option<bool> {
        let bank = match &mut self.bank {
            CurveBank::Ready(bank) => bank,
            work => {
                if let Some(bank) = engine_bank
                    .as_ref()
                    .filter(|bank| bank.matches(&self.profile, self.rate))
                {
                    *work = CurveBank::Ready(bank.prepared);
                } else if let CurveBank::Designing(design) = work {
                    if let Some(prepared) = design.poll().ok()? {
                        *work = CurveBank::Ready(prepared);
                    }
                } else {
                    *work = CurveBank::Designing(Preparation::new(&self.profile, self.rate).ok()?);
                }
                return Some(false);
            }
        };
        let hz = if self.column == 123 {
            20_000.0
        } else {
            self.hz
        };
        let db = bank.response_db(hz)?;
        self.response[self.column] = (db * 10.0 + 0.5f64.copysign(db)) as i16;
        for (column, center) in self.centers.iter_mut().zip(self.frequencies) {
            if *column == 125 && f64::from(center) <= hz * HALF_COLUMN_RATIO {
                *column = 2 + self.column as u8;
            }
        }
        self.hz *= COLUMN_RATIO;
        self.column += 1;
        Some(self.column == self.response.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opendac::peq::builtin;

    fn request(profile: Profile) -> EngineRequest {
        EngineRequest {
            revision: 1,
            profile,
            enabled: true,
            dry: false,
            policy: Policy::Manual,
            allow_increase: false,
            preference: None,
        }
    }

    #[test]
    fn retained_trim_survives_disable_and_dry_and_admits_high_rate_wet() {
        let mut wanted = request(builtin(1));
        let bank = Prepared::new(&wanted.profile, 48_000).unwrap();
        wanted.dry = true;
        let (dry, ceiling) = plan(wanted, Some(&bank), 48_000, -80, -30);
        assert_eq!(
            (dry.mode, dry.state.trim, ceiling),
            (PeqMode::Dry, -80, -30)
        );
        wanted.dry = false;
        let fast_bank = Prepared::new(&wanted.profile, 96_000).unwrap();
        let (wet, _) = plan(wanted, Some(&fast_bank), 96_000, -80, -30);
        assert_eq!(wet.mode, PeqMode::Wet);
        assert!(wet.state.trim <= -80);
        assert!(wet.safety <= -80);
        wanted.enabled = false;
        let (off, _) = plan(wanted, Some(&bank), 48_000, -80, -30);
        assert_eq!((off.mode, off.state.trim), (PeqMode::Off, -80));
        wanted.allow_increase = true;
        let (approved, _) = plan(wanted, Some(&bank), 48_000, -80, -30);
        assert_eq!(approved.state.trim, 0);
    }

    #[test]
    fn gain_increase_requires_approval() {
        let mut profile = Profile::FLAT;
        profile.preamp = 30;
        let mut wanted = request(profile);
        let (retained, _) = plan(wanted, Some(&Prepared::BYPASS), 48_000, -20, -20);
        assert_eq!(retained.state.trim, -20);
        wanted.allow_increase = true;
        let (approved, _) = plan(wanted, Some(&Prepared::BYPASS), 48_000, -20, -20);
        assert_eq!(approved.state.trim, 30);
        assert!(approved.state.risk);
        assert_eq!(approved.safety, 0);
    }

    #[test]
    fn auto_never_relaxes_existing_attenuation() {
        let mut wanted = request(builtin(1));
        wanted.policy = Policy::Auto;
        let bank = Prepared::new(&wanted.profile, 48_000).unwrap();
        let (auto, _) = plan(wanted, Some(&bank), 48_000, 0, 0);
        let required = i16::try_from(auto.state.required.unwrap()).unwrap();
        assert!(auto.state.trim <= -required);
        let (retained, _) = plan(wanted, Some(&bank), 48_000, -100, 0);
        assert_eq!(retained.state.trim, -100);
    }

    #[test]
    fn track_start_suspends_when_retained_trim_cannot_be_queued() {
        let mut control = PeqControl {
            trim: -60,
            ..PeqControl::default()
        };
        let mut slot = Slot::at_rate(48_000);
        slot.reject = true;
        assert!(
            control
                .service(&mut slot, &mut Equalizer::default(), 0, true)
                .suspend
        );
        slot.reject = false;
        assert!(
            !control
                .service(&mut slot, &mut Equalizer::default(), 250, true)
                .suspend
        );
    }

    #[test]
    fn track_start_primes_trim_before_retirement_and_rebuilds_at_new_rate() {
        let mut control = PeqControl::default();
        let mut eq = Equalizer::default();
        let mut wanted = request(builtin(1));
        wanted.policy = Policy::Auto;
        wanted.preference = Some(Id::BuiltIn(1));
        control.wanted = Some(wanted);
        control.trim = -80;
        control.ceiling = -30;

        let mut slot = Slot::at_rate(44_100);
        let update = control.service(&mut slot, &mut eq, 0, true);
        assert!(update.preference.is_none());
        assert_eq!(slot.native_peq_status().revision, 0);
        slot.retire_block(480);
        let primed = slot.native_peq_status();
        assert_ne!(primed.revision, 0);
        assert_eq!(primed.mode, PeqMode::Skip);

        for step in 1..2_000 {
            let update = control.service(&mut slot, &mut eq, step * 250, true);
            assert!(update.preference.is_none());
            if control.submitted.is_some() {
                break;
            }
        }
        assert_eq!(slot.native_peq_status(), primed);
        slot.retire_block(960);
        slot.retire_block(1_440);
        let status = slot.native_peq_status();
        assert_ne!(status.revision, primed.revision);
        assert_eq!(status.mode, PeqMode::Wet);
        let update = control.service(&mut slot, &mut eq, 500_000, true);
        let preference = update.preference.unwrap();
        assert_eq!(preference.id, Id::BuiltIn(1));
        assert_eq!(preference.profile, wanted.profile);
        assert_eq!(preference.policy, Policy::Auto);
        assert!(preference.enabled);
        assert!(
            control
                .service(&mut slot, &mut eq, 500_250, true)
                .preference
                .is_none()
        );

        let mut idle = Slot::at_rate(0);
        control.service(&mut idle, &mut eq, 500_500, true);
        let mut fast = Slot::at_rate(96_000);
        control.service(&mut fast, &mut eq, 500_750, true);
        fast.retire_block(480);
        assert_eq!(fast.native_peq_status().mode, PeqMode::Skip);
    }

    #[test]
    fn playback_defers_curve_work_until_the_editor_is_visible() {
        let mut eq = Equalizer::default();
        eq.restore(None, false, Policy::Manual);
        let mut slot = Slot::at_rate(48_000);
        let mut control = PeqControl::default();

        control.service(&mut slot, &mut eq, 0, false);
        assert!(control.curve.is_none());
        control.service(&mut slot, &mut eq, 250, true);
        assert!(control.curve.is_some());
        control.service(&mut slot, &mut eq, 500, false);
        assert_eq!(control.curve.as_ref().unwrap().column, 0);
    }

    #[test]
    fn graph_columns_and_isolated_disabled_shape() {
        let mut profile = builtin(1);
        profile.bands[0].enabled = false;
        for (band, hz) in profile.bands[1..].iter_mut().zip([20, 200, 2_000, 20_000]) {
            band.hz = hz;
        }
        let mut curve = Curve::new(
            CurveRequest {
                revision: 1,
                profile,
                rate: 48_000,
                band_only: Some(0),
            },
            &None,
        )
        .unwrap();
        while !curve.step(&None).unwrap() {}
        assert_eq!(&curve.centers[1..5], &[2, 43, 84, 125]);
        assert!(curve.response[0] > 0);
        assert_eq!(curve.response[123], 0);
    }
}
