//! Offline OLED update planning for a configured panel. See docs/display-power.md.

use crate::{oled::Brightness, power::Display};
use echolab::ui::Framebuffer;

/// Logical operations for an offline executor. A flush writes all four pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action<'a> {
    DisableDisplay,
    SetContrast(Brightness),
    Flush(&'a Framebuffer),
    EnableDisplay,
}

pub struct DisplayPower {
    bright: Brightness,
    dim: Brightness,
    // None means the latest enable or disable may have taken effect.
    enabled: Option<bool>,
    contrast: Option<Brightness>,
    frame: Option<Framebuffer>,
}

impl DisplayPower {
    /// Start after successful configuration, with the panel enabled at
    /// `bright` and its pixels untracked. None uses the bright level for dim.
    pub const fn new(bright: Brightness, dim: Option<Brightness>) -> Self {
        Self {
            bright,
            dim: match dim {
                Some(level) => level,
                None => bright,
            },
            enabled: Some(true),
            contrast: Some(bright),
            frame: None,
        }
    }

    /// Preview the first outstanding action without changing state.
    pub fn next_action<'a>(&self, display: Display, frame: &'a Framebuffer) -> Option<Action<'a>> {
        let contrast = match display {
            Display::Bright => self.bright,
            Display::Dim => self.dim,
            Display::Blank => {
                return (self.enabled != Some(false)).then_some(Action::DisableDisplay);
            }
        };
        let contrast_changed = self.contrast != Some(contrast);
        let frame_changed = self.frame.as_ref() != Some(frame);

        if self.enabled.is_none() && (contrast_changed || frame_changed) {
            // A failed visibility change may have left old content visible.
            // Confirm off before changing the wake frame or contrast.
            Some(Action::DisableDisplay)
        } else if contrast_changed {
            Some(Action::SetContrast(contrast))
        } else if frame_changed {
            Some(Action::Flush(frame))
        } else if self.enabled != Some(true) {
            Some(Action::EnableDisplay)
        } else {
            None
        }
    }

    /// Apply pending operations in order, stopping at the first error.
    ///
    /// Return success from `execute` only after a whole action completes. A
    /// partial failure makes that action's result unknown. Call again with the
    /// latest intent and pixels. A failed flush retries from the first page.
    pub fn update<E>(
        &mut self,
        display: Display,
        frame: &Framebuffer,
        mut execute: impl FnMut(Action<'_>) -> Result<(), E>,
    ) -> Result<(), E> {
        while let Some(action) = self.next_action(display, frame) {
            let result = execute(action);
            let success = result.is_ok();
            match action {
                Action::DisableDisplay => {
                    self.enabled = success.then_some(false);
                    self.frame = None;
                    self.contrast = None;
                }
                Action::SetContrast(level) => self.contrast = success.then_some(level),
                Action::Flush(pixels) => self.frame = success.then(|| pixels.clone()),
                Action::EnableDisplay => self.enabled = success.then_some(true),
            }
            result?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power::{Power, State, Step};
    use echolab::ui::{Event, Ui};

    use Action::*;
    use Brightness::{Level0, Level2};

    fn expect(
        planner: &mut DisplayPower,
        display: Display,
        frame: &Framebuffer,
        actions: &[Action<'_>],
    ) {
        let mut actions = actions.iter();
        assert_eq!(
            planner.update(display, frame, |action| {
                assert_eq!(Some(&action), actions.next());
                Ok(())
            }),
            Ok::<_, ()>(())
        );
        assert_eq!(actions.next(), None);
    }

    #[test]
    fn default_ui_stays_on_and_equal_pixels_are_transferred_once() {
        let mut ui = Ui::default();
        let power = Power::new(0, 0, 0);
        let mut planner = DisplayPower::new(Level2, None);
        let mut first = Framebuffer::default();
        ui.render(&mut first);
        expect(
            &mut planner,
            power.display(0, &ui),
            &first,
            &[Flush(&first)],
        );

        ui.tick(120_000);
        let mut redraw = Framebuffer::default();
        ui.render(&mut redraw);
        assert_eq!(redraw, first);
        assert_eq!(power.display(120_000_000, &ui), Display::Bright);
        expect(&mut planner, power.display(120_000_000, &ui), &redraw, &[]);
        expect(&mut planner, Display::Dim, &redraw, &[]);

        redraw.rotate_180();
        assert_ne!(redraw, first);
        expect(&mut planner, Display::Bright, &redraw, &[Flush(&redraw)]);
    }

    #[test]
    fn dim_and_input_restore_only_contrast_for_unchanged_pixels() {
        let mut ui = Ui::default();
        let mut power = Power::new(0, 1000, 0);
        let frame = Framebuffer::hello();
        let mut planner = DisplayPower::new(Level2, Some(Level0));
        expect(
            &mut planner,
            power.display(0, &ui),
            &frame,
            &[Flush(&frame)],
        );
        expect(
            &mut planner,
            power.display(1_000_000, &ui),
            &frame,
            &[SetContrast(Level0)],
        );
        expect(&mut planner, power.display(1_000_001, &ui), &frame, &[]);
        assert!(power.input(1_000_002, &mut ui, Event::Back));
        expect(
            &mut planner,
            power.display(1_000_002, &ui),
            &frame,
            &[SetContrast(Level2)],
        );
    }

    #[test]
    fn ui_timeout_disables_once_and_wake_flushes_current_frame_before_enable() {
        let mut ui = Ui::default();
        for event in [Event::Rotate(-1), Event::Select, Event::Rotate(1)] {
            ui.input(event);
        }
        let mut power = Power::new(0, 0, 0);
        let mut planner = DisplayPower::new(Level2, Some(Level0));
        let mut frame = Framebuffer::default();
        ui.render(&mut frame);
        expect(&mut planner, Display::Bright, &frame, &[Flush(&frame)]);

        ui.tick(15_000);
        let hidden = Framebuffer::hello();
        let blank = power.display(15_000_000, &ui);
        assert_eq!(blank, Display::Blank);
        expect(&mut planner, blank, &frame, &[DisableDisplay]);
        expect(&mut planner, blank, &hidden, &[]);

        assert!(power.input(15_000_001, &mut ui, Event::Back));
        ui.render(&mut frame);
        assert_ne!(frame, hidden);
        expect(
            &mut planner,
            power.display(15_000_001, &ui),
            &frame,
            &[SetContrast(Level2), Flush(&frame), EnableDisplay],
        );
        expect(&mut planner, Display::Bright, &frame, &[]);
    }

    #[test]
    fn failed_shutdown_blank_retries_before_acknowledgment() {
        let ui = Ui::default();
        let mut power = Power::new(0, 0, 0);
        let frame = Framebuffer::hello();
        let mut planner = DisplayPower::new(Level2, Some(Level0));
        power.request_shutdown();
        assert!(power.complete(Step::SilenceAudio));
        assert!(power.complete(Step::FinishStorage));
        let blank = power.display(0, &ui);
        assert_eq!(
            planner.update(blank, &frame, |action| {
                assert_eq!(action, DisableDisplay);
                Err(())
            }),
            Err(())
        );
        assert!(matches!(
            power.state(),
            State::Stopping(_, Step::BlankDisplay)
        ));
        expect(&mut planner, blank, &frame, &[DisableDisplay]);
        assert!(power.complete(Step::BlankDisplay));
        expect(&mut planner, power.display(0, &ui), &frame, &[]);
    }

    #[test]
    fn wake_retries_each_failed_action_without_replaying_successes() {
        let frame = Framebuffer::hello();
        let wake = [SetContrast(Level0), Flush(&frame), EnableDisplay];
        for (failed, _) in wake.iter().enumerate() {
            let mut planner = DisplayPower::new(Level2, Some(Level0));
            expect(&mut planner, Display::Blank, &frame, &[DisableDisplay]);
            let mut attempted = 0;
            assert_eq!(
                planner.update(Display::Dim, &frame, |action| {
                    let index = attempted;
                    attempted += 1;
                    assert_eq!(action, wake[index]);
                    if index == failed { Err(index) } else { Ok(()) }
                }),
                Err(failed)
            );
            assert_eq!(attempted, failed + 1);
            expect(&mut planner, Display::Dim, &frame, &wake[failed..]);
        }
    }

    #[test]
    fn partial_flush_invalidates_the_previous_frame_even_if_requested_again() {
        let previous = Framebuffer::hello();
        let next = Framebuffer::default();
        let mut planner = DisplayPower::new(Level2, None);
        expect(
            &mut planner,
            Display::Bright,
            &previous,
            &[Flush(&previous)],
        );
        assert_eq!(
            planner.update(Display::Bright, &next, |action| {
                assert_eq!(action, Flush(&next));
                Err(())
            }),
            Err(())
        );
        expect(
            &mut planner,
            Display::Bright,
            &previous,
            &[Flush(&previous)],
        );
    }

    #[test]
    fn changed_wake_content_is_updated_behind_a_confirmed_disable() {
        let previous = Framebuffer::hello();
        let next = Framebuffer::default();
        let mut planner = DisplayPower::new(Level2, None);
        expect(&mut planner, Display::Blank, &previous, &[DisableDisplay]);
        assert_eq!(
            planner.update(Display::Bright, &previous, |action| {
                if action == EnableDisplay {
                    Err(())
                } else {
                    Ok(())
                }
            }),
            Err(())
        );
        expect(
            &mut planner,
            Display::Bright,
            &next,
            &[
                DisableDisplay,
                SetContrast(Level2),
                Flush(&next),
                EnableDisplay,
            ],
        );
    }
}
