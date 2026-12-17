//! Editable, time-bounded stereo source for live playback.

use super::{Case, Plan, Wave, render::Renderer};

const FRAMES: u32 = Case::REFERENCE.ms as u32 * (crate::SAMPLE_RATE / 1000);
const FADE_SHIFT: u32 = 7;
const FADE_FRAMES: u32 = 1 << FADE_SHIFT;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Edit(Case),
    Pause,
    Resume,
}

enum State {
    Running,
    FadingDown { left: u32, edit: Option<Case> },
    Paused,
    FadingUp { left: u32 },
}

pub struct Source {
    renderer: Renderer,
    state: State,
    silent: u32,
}

impl Default for Source {
    fn default() -> Self {
        Self::new()
    }
}

impl Source {
    pub fn new() -> Self {
        Self {
            renderer: Renderer::new(Plan::new(&[Case::REFERENCE], 0).unwrap()),
            state: State::Running,
            silent: 0,
        }
    }

    /// Apply an action at the producer's next output frame.
    pub fn apply(&mut self, action: Action) -> bool {
        let remaining = self.remaining();
        if remaining == 0 {
            return false;
        }
        if let Action::Edit(case) = action
            && (!case.valid()
                || !matches!(
                    case.wave,
                    Wave::Sine | Wave::Square | Wave::Triangle | Wave::Saw
                ))
        {
            return false;
        }

        self.state = match (&self.state, action) {
            (State::Running, Action::Edit(case)) if remaining >= 2 * FADE_FRAMES => {
                State::FadingDown {
                    left: FADE_FRAMES,
                    edit: Some(case),
                }
            }
            (State::Running, Action::Pause) if remaining >= FADE_FRAMES => State::FadingDown {
                left: FADE_FRAMES,
                edit: None,
            },
            (State::Paused, Action::Edit(case)) => {
                self.renderer.edit_oscillator(case);
                State::Paused
            }
            (State::Paused, Action::Resume) if remaining >= FADE_FRAMES => {
                State::FadingUp { left: FADE_FRAMES }
            }
            _ => return false,
        };
        true
    }

    pub fn next_frame(&mut self) -> Option<[i32; 2]> {
        if self.remaining() == 0 {
            return None;
        }

        let gain = match &mut self.state {
            State::Running => return self.renderer.next_frame(),
            State::Paused => {
                self.silent += 1;
                return Some([0; 2]);
            }
            State::FadingDown { left, .. } => {
                *left -= 1;
                *left
            }
            State::FadingUp { left } => {
                *left -= 1;
                FADE_FRAMES - *left
            }
        };

        let frame = self.renderer.next_frame()?;
        if gain == 0 {
            if let State::FadingDown { edit, .. } = self.state {
                self.state = match edit {
                    Some(case) => {
                        self.renderer.edit_oscillator(case);
                        State::FadingUp { left: FADE_FRAMES }
                    }
                    None => State::Paused,
                };
            }
        } else if gain == FADE_FRAMES {
            self.state = State::Running;
        }
        Some(frame.map(|word| ((i64::from(word) * i64::from(gain)) >> FADE_SHIFT) as i32))
    }

    /// Current playback mode as reported by EDT1.
    pub fn mode(&self) -> u32 {
        match self.state {
            State::Running => 0,
            State::FadingDown { .. } => 1,
            State::Paused => 2,
            State::FadingUp { .. } => 3,
        }
    }

    /// Number of output frames emitted while fully paused.
    pub fn silent(&self) -> u32 {
        self.silent
    }

    fn remaining(&self) -> u32 {
        FRAMES - self.renderer.frames_sent() - self.silent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::Route;

    fn reference(case: Case) -> Renderer {
        Renderer::new(Plan::new(&[case], 0).unwrap())
    }

    fn advance(source: &mut Source, frames: u32) {
        for _ in 0..frames {
            source.next_frame().unwrap();
        }
    }

    fn scaled(renderer: &mut Renderer, gain: u32) -> Option<[i32; 2]> {
        renderer
            .next_frame()
            .map(|frame| frame.map(|word| ((i64::from(word) * i64::from(gain)) >> 7) as i32))
    }

    #[test]
    fn unedited_source_matches_the_reference_for_the_full_budget() {
        let mut source = Source::new();
        let mut baseline = reference(Case::REFERENCE);
        for _ in 0..96_000 {
            assert_eq!(source.next_frame(), baseline.next_frame());
        }
        assert_eq!(source.next_frame(), None);
        assert_eq!(source.silent(), 0);
        assert_eq!(source.mode(), 0);
    }

    #[test]
    fn running_edit_preserves_phase_and_applies_all_parameters_at_the_turn() {
        let mut source = Source::new();
        let mut before = reference(Case::REFERENCE);
        for _ in 0..521 {
            assert_eq!(source.next_frame(), before.next_frame());
        }

        let case = Case {
            wave: Wave::Triangle,
            route: Route::Anti,
            hz: 500,
            attenuation: 31,
            ..Case::REFERENCE
        };
        let mut after = reference(case);
        // At the edit the old oscillator has advanced 649 times at 1 kHz.
        // At 500 Hz, 626 advances land on the same phase, past the ramp.
        for _ in 0..626 {
            after.next_frame().unwrap();
        }

        assert!(source.apply(Action::Edit(case)));
        for gain in (0..128).rev() {
            assert_eq!(source.mode(), 1);
            assert_eq!(source.next_frame(), scaled(&mut before, gain));
        }
        for gain in 1..=128 {
            assert_eq!(source.mode(), 3);
            assert_eq!(source.next_frame(), scaled(&mut after, gain));
        }
        assert_eq!(source.mode(), 0);
        for _ in 0..96 {
            assert_eq!(source.next_frame(), after.next_frame());
        }
        assert_eq!(source.silent(), 0);
    }

    #[test]
    fn pause_freezes_phase_and_case_ramp_but_spends_output_frames() {
        let mut source = Source::new();
        let mut baseline = reference(Case::REFERENCE);
        assert!(source.apply(Action::Pause));
        for gain in (0..128).rev() {
            assert_eq!(source.mode(), 1);
            assert_eq!(source.next_frame(), scaled(&mut baseline, gain));
            assert_eq!(source.silent(), 0);
        }
        for silent in 1..=301 {
            assert_eq!(source.mode(), 2);
            assert_eq!(source.next_frame(), Some([0; 2]));
            assert_eq!(source.silent(), silent);
        }
        assert!(source.apply(Action::Resume));
        for gain in 1..=128 {
            assert_eq!(source.mode(), 3);
            assert_eq!(source.next_frame(), scaled(&mut baseline, gain));
        }
        assert_eq!(source.mode(), 0);
        for _ in 0..(96_000 - 301 - 256) {
            assert_eq!(source.next_frame(), baseline.next_frame());
        }
        assert_eq!(source.next_frame(), None);
        assert!(baseline.next_frame().is_some());
        assert_eq!(source.silent(), 301);
    }

    #[test]
    fn paused_edit_can_be_replaced_before_resuming_at_the_frozen_phase() {
        let mut source = Source::new();
        let mut baseline = reference(Case::REFERENCE);
        advance(&mut source, 5);
        assert!(source.apply(Action::Pause));
        advance(&mut source, 128);

        let case = Case {
            wave: Wave::Square,
            hz: 1337,
            ..Case::REFERENCE
        };
        assert!(source.apply(Action::Edit(case)));
        assert_eq!(source.mode(), 2);
        assert_eq!(source.next_frame(), Some([0; 2]));
        // Restore the starting oscillator using the opposite channel route.
        // Its output should match the reference from the first resumed frame.
        assert!(source.apply(Action::Edit(Case {
            route: Route::Right,
            ..Case::REFERENCE
        })));
        assert_eq!(source.mode(), 2);
        for _ in 0..133 {
            baseline.next_frame().unwrap();
        }
        assert!(source.apply(Action::Resume));
        for gain in 1..=128 {
            let [sample, _] = scaled(&mut baseline, gain).unwrap();
            assert_eq!(source.next_frame(), Some([0, sample]));
        }
        assert_eq!(source.silent(), 1);
    }

    #[test]
    fn rejects_invalid_edits_and_commands_in_the_wrong_mode() {
        let mut source = Source::new();
        let case = Case::REFERENCE;
        let edit = Action::Edit(case);
        assert!(!source.apply(Action::Resume));
        for wave in [
            Wave::Silence,
            Wave::White,
            Wave::Pink,
            Wave::Brown,
            Wave::Linear,
            Wave::Log,
        ] {
            assert!(!source.apply(Action::Edit(Case { wave, ..case })));
        }
        for case in [
            Case { hz: 19, ..case },
            Case { hz: 20_001, ..case },
            Case {
                attenuation: 17,
                ..case
            },
            Case {
                attenuation: 61,
                ..case
            },
            Case { ms: 0, ..case },
        ] {
            assert!(!source.apply(Action::Edit(case)));
        }
        assert_eq!(source.mode(), 0);
        assert!(source.apply(edit));
        for mode in [1, 3] {
            assert_eq!(source.mode(), mode);
            for action in [edit, Action::Pause, Action::Resume] {
                assert!(!source.apply(action));
            }
            advance(&mut source, 128);
        }
        assert!(source.apply(Action::Pause));
        advance(&mut source, 128);
        assert!(!source.apply(Action::Pause));
    }

    #[test]
    fn actions_use_the_remaining_output_budget_including_paused_frames() {
        let mut source = Source::new();
        let edit = Action::Edit(Case::REFERENCE);
        advance(&mut source, 96_000 - 256);
        assert!(source.apply(edit));
        advance(&mut source, 256);
        assert_eq!(source.mode(), 0);
        for action in [edit, Action::Pause, Action::Resume] {
            assert!(!source.apply(action));
        }

        let mut source = Source::new();
        advance(&mut source, 96_000 - 255);
        assert!(!source.apply(edit));
        advance(&mut source, 127);
        assert!(source.apply(Action::Pause));
        advance(&mut source, 128);
        assert_eq!(source.mode(), 2);
        assert_eq!(source.next_frame(), None);
        assert!(!source.apply(edit));

        let mut source = Source::new();
        advance(&mut source, 96_000 - 127);
        assert!(!source.apply(Action::Pause));

        for pause_frames in [19, 20] {
            let mut source = Source::new();
            advance(&mut source, 96_000 - 128 - 128 - 19);
            assert!(source.apply(Action::Pause));
            advance(&mut source, 128 + pause_frames);
            assert_eq!(source.silent(), pause_frames);
            assert_eq!(source.apply(Action::Resume), pause_frames == 19);
            advance(&mut source, 147 - pause_frames);
            assert_eq!(source.next_frame(), None);
        }
    }
}
