//! Virtual Nano only. Never route these commands through DeviceTransport.
use super::*;
use opendac::device_protocol::{diagnostic, power};

// Leave the linked player's five-second standby and startup release filter intact.
const STANDBY_RELEASE_MS: u64 = 5250;

#[derive(Default)]
pub(super) struct Wheel {
    hold: Hold,
    pressed: Option<u64>,
    pending: bool,
    standby_until: Option<u64>,
    accepted: Option<(WheelStage, Instant)>,
    stopping: Option<u64>,
    error: Option<String>,
}

impl Wheel {
    pub(super) fn terminal(&self) -> bool {
        self.accepted.is_some()
    }
}

impl<S: AudioSink> Engine<S> {
    fn ms(&self) -> u64 {
        self.nano.cycles() / BOARD_CYCLES_PER_MS
    }

    pub(super) fn input(&mut self, input: VirtualInput) {
        if self.halted
            || self.wheel.terminal()
            || self.wheel.stopping.is_some()
            || self.wheel.standby_until.is_some()
        {
            return;
        }
        let now = self.ms();
        let awake = self.nano.frame() != &[0; 512];
        match input {
            VirtualInput::Loader(true) if awake && self.wheel.pressed.is_none() => {
                self.wheel.hold.begin(Gesture::Loader, now)
            }
            VirtualInput::Loader(true) => (),
            VirtualInput::Loader(false) => self.advance_hold(Some(Gesture::Loader)),
            VirtualInput::Cancel => {
                self.wheel.pending = false;
                self.wheel.hold.cancel();
                self.release_gpio();
            }
            VirtualInput::Button(Event::WheelPress) => {
                if self.wheel.pressed.is_none() {
                    self.wheel.pressed = Some(now);
                    self.wheel.pending = awake;
                    self.gpio(Event::WheelPress);
                }
            }
            VirtualInput::Button(Event::WheelRelease) => {
                self.advance_hold(Some(Gesture::Wheel));
                if self.wheel.standby_until.is_none() {
                    self.release_gpio();
                }
            }
            VirtualInput::Button(event) => {
                self.wheel.pending = false;
                self.wheel.hold.cancel();
                self.gpio(event);
            }
        }
    }

    fn release_gpio(&mut self) {
        self.wheel.pending = false;
        if self.wheel.pressed.take().is_some() {
            self.gpio(Event::WheelRelease);
        }
    }

    pub(super) fn advance_hold(&mut self, release: Option<Gesture>) {
        let now = self.ms();
        if let Some(until) = self.wheel.standby_until {
            if now >= until {
                self.release_gpio();
                self.wheel.standby_until = None;
            }
            return;
        }
        if let Some(next) = self.wheel.stopping {
            if now >= next {
                self.wheel.stopping = None;
                self.power(power::Command::Status);
            }
            return;
        }
        if self.wheel.pending
            && let Some(edge) = self.nano.wheel_since_us()
        {
            let start = edge.div_ceil(1000);
            if self.wheel.pressed.is_some_and(|at| start >= at) {
                self.wheel.pending = false;
                self.wheel.pressed = Some(start);
                self.wheel.hold.begin(Gesture::Wheel, start);
            }
        }
        if let Some(action) = self.wheel.hold.advance(now, release) {
            if action == Action::Standby {
                // Continue the same GPIO level only after the user releases.
                // Run bounded startup quanta until the guest samples standby.
                let until = self.wheel.pressed.unwrap() + STANDBY_RELEASE_MS;
                self.wheel.standby_until = Some(until);
                self.mute();
                self.transition_until = Some(until * BOARD_CYCLES_PER_MS);
                return;
            }
            self.release_gpio();
            if let Err(e) = self.nano.device_enumerate() {
                self.wheel.error = Some(e);
                return;
            }
            if action == Action::Shutdown {
                self.power(power::Command::Shutdown);
            } else {
                match self.nano.device_exchange(&diagnostic::loader_request(1)) {
                    Ok(reply) if reply[1] == 0x85 && diagnostic::decode(&reply, 1).is_some() => {
                        self.accept(WheelStage::EnteringLoader)
                    }
                    _ => self.wheel.error = Some("Loader rejected".into()),
                }
            }
        }
        // A waking or cancelled press must never reach legacy standby.
        if self
            .wheel
            .pressed
            .is_some_and(|start| now.saturating_sub(start) >= opendac::ui::hold::SHUTDOWN_MS)
        {
            self.release_gpio();
        }
    }

    fn power(&mut self, command: power::Command) {
        let request = power::request(1, command);
        match self.nano.device_exchange(&request) {
            Ok(reply) if reply == power::response(&request, power::Stage::Quiesced, false) => {
                self.accept(WheelStage::PoweringOff)
            }
            Ok(reply)
                if [
                    power::Stage::SilenceAudio,
                    power::Stage::FinishStorage,
                    power::Stage::BlankDisplay,
                ]
                .iter()
                .any(|&s| reply == power::response(&request, s, false)) =>
            {
                self.wheel.stopping = Some(self.ms() + 20)
            }
            _ => self.wheel.error = Some("Shutdown rejected or blocked".into()),
        }
    }

    fn accept(&mut self, stage: WheelStage) {
        self.mute();
        self.wheel.accepted = Some((stage, Instant::now() + Duration::from_millis(FLASH_MS)));
    }
}

impl Snapshot {
    pub(super) fn paint(&mut self, engine: &mut Engine<impl AudioSink>) {
        if self.error.is_none() {
            self.error = engine.wheel.error.take();
        }
        let overlay = if self.halted || self.error.is_some() {
            engine.wheel.pending = false;
            engine.wheel.hold.cancel();
            None
        } else if let Some((stage, until)) = engine.wheel.accepted {
            if Instant::now() >= until {
                self.pixels.fill(0);
                self.halted = true;
                engine.halted = true;
                return;
            }
            Some((stage, 21))
        } else {
            engine.wheel.hold.preview(engine.ms())
        };
        if let Some((stage, bars)) = overlay {
            if self.overlay != overlay {
                let mut frame = Framebuffer::default();
                draw_wheel_hold(&mut frame, stage, bars);
                for (i, b) in self.pixels.iter_mut().enumerate() {
                    *b = (0..8).fold(0, |v, y| {
                        v | (u8::from(frame.pixel(i % 128, i / 128 * 8 + y)) << y)
                    });
                }
            }
        } else {
            self.pixels = *engine.nano.frame();
        }
        self.overlay = overlay;
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use VirtualInput::{Button, Cancel, Loader};

    fn advance(e: &mut Engine<NanoSound>, ms: u64) {
        let end = e.ms() + ms;
        while e.ms() < end && !e.wheel.terminal() {
            e.step().unwrap();
            e.advance_hold(None);
        }
        assert!(e.wheel.error.is_none(), "{:?}", e.wheel.error);
    }

    #[test]
    fn unsupported_guest_never_flashes_or_retries() {
        let nano = Nano::load(&super::super::tests::minimal_firmware()).unwrap();
        let mut e = Engine::new(nano, Instant::now(), NanoSound::default());
        e.wheel.hold.begin(Gesture::Loader, 0);
        e.nano.run(37_000_000).unwrap();
        e.advance_hold(None);
        assert!(e.wheel.error.take().is_some());
        e.advance_hold(Some(Gesture::Loader));
        assert!(!e.wheel.terminal());
        assert!(e.wheel.error.is_none());
    }

    fn player() -> Engine<NanoSound> {
        let image = std::fs::read(opendac_xtask::player::test_image()).unwrap();
        let mut e = Engine::new(
            Nano::load(&image).unwrap(),
            Instant::now(),
            NanoSound::default(),
        );
        advance(&mut e, 350);
        assert_ne!(e.nano.frame(), &[0; 512]);
        e
    }

    #[test]
    #[ignore = "requires linked player"]
    fn linked_terminal_actions() {
        for (trigger, expected, duration) in [
            (Loader(true), WheelStage::EnteringLoader, 1500),
            (Button(Event::WheelPress), WheelStage::PoweringOff, 4000),
        ] {
            let mut e = player();
            e.input(trigger);
            advance(&mut e, duration - 4);
            assert!(!e.wheel.terminal());
            advance(&mut e, 400);
            assert_eq!(e.wheel.accepted.unwrap().0, expected);
            e.input(Button(Event::WheelRelease));
            let mut s = Snapshot::new([0; 512]);
            s.paint(&mut e);
            assert_eq!(s.overlay, Some((expected, 21)));
            e.wheel.accepted.as_mut().unwrap().1 = Instant::now();
            s.paint(&mut e);
            assert_eq!(s.pixels, [0; 512]);
            assert!(e.halted);
        }
    }

    #[test]
    #[ignore = "requires linked player"]
    fn linked_cancel_restores_post_back_view_without_click() {
        let mut e = player();
        let home = *e.nano.frame();
        e.input(Button(Event::Select));
        advance(&mut e, 350);
        assert_ne!(e.nano.frame(), &home);
        e.input(Button(Event::WheelPress));
        advance(&mut e, 900);
        assert_eq!(e.nano.frame(), &home);
        advance(&mut e, 1800);
        let mut s = Snapshot::new(home);
        s.paint(&mut e);
        assert_eq!(s.overlay.unwrap().0, WheelStage::Shutdown);
        e.input(Button(Event::WheelRelease));
        advance(&mut e, 400);
        s.paint(&mut e);
        assert_eq!(s.pixels, home);
        e.input(Button(Event::WheelPress));
        advance(&mut e, 1600);
        e.input(Cancel);
        advance(&mut e, 400);
        assert_eq!(e.nano.frame(), &home);
        assert!(e.wheel.standby_until.is_none());
    }

    #[test]
    #[ignore = "requires linked player"]
    fn linked_cancel_standby_and_wake() {
        let mut e = player();
        e.input(Loader(true));
        advance(&mut e, 1400);
        e.input(Cancel);
        e.input(Button(Event::WheelPress));
        advance(&mut e, 1800);
        e.input(Button(Event::Rotate(1)));
        advance(&mut e, 3600);
        e.input(Button(Event::WheelRelease));
        advance(&mut e, 100);
        assert_ne!(e.nano.frame(), &[0; 512]);
        e.input(Button(Event::WheelPress));
        advance(&mut e, 1550);
        e.input(Button(Event::WheelRelease));
        advance(&mut e, 4000);
        assert_eq!(e.nano.frame(), &[0; 512]);
        e.input(Button(Event::WheelPress));
        advance(&mut e, 60);
        e.input(Button(Event::WheelRelease));
        advance(&mut e, 300);
        assert_ne!(e.nano.frame(), &[0; 512]);
    }
}
