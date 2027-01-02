//! Forward wheel edges to the guest and adapt the emulator-only Loader shortcut.
use super::*;
use opendac::device_protocol::diagnostic;

#[derive(Default)]
pub(super) struct Wheel {
    pressed: bool,
    loader: Hold,
    loader_flash_until: Option<Instant>,
    error: Option<String>,
}

impl Wheel {
    pub(super) fn terminal(&self) -> bool {
        self.loader_flash_until.is_some()
    }
}

impl<S: AudioSink> Engine<S> {
    fn ms(&self) -> u64 {
        self.nano.cycles() / BOARD_CYCLES_PER_MS
    }

    pub(super) fn input(&mut self, input: VirtualInput) {
        if self.halted || self.wheel.terminal() {
            return;
        }
        match input {
            VirtualInput::Loader(true) if !self.wheel.pressed && self.nano.frame() != &[0; 512] => {
                self.wheel.loader.begin(Gesture::Loader, self.ms())
            }
            VirtualInput::Loader(true) => (),
            VirtualInput::Loader(false) => self.advance_loader(Some(Gesture::Loader)),
            VirtualInput::Cancel => {
                self.wheel.loader.cancel();
                self.release_gpio();
            }
            VirtualInput::Button(Event::WheelPress) => {
                if !self.wheel.pressed {
                    self.wheel.loader.cancel();
                    self.wheel.pressed = true;
                    self.gpio(Event::WheelPress);
                }
            }
            VirtualInput::Button(Event::WheelRelease) => self.release_gpio(),
            VirtualInput::Button(event) => {
                self.wheel.loader.cancel();
                self.gpio(event);
            }
        }
    }

    fn release_gpio(&mut self) {
        if std::mem::take(&mut self.wheel.pressed) {
            self.gpio(Event::WheelRelease);
        }
    }

    pub(super) fn advance_loader(&mut self, release: Option<Gesture>) {
        if self.wheel.loader.advance(self.ms(), release) != Some(Action::Loader) {
            return;
        }
        if let Err(e) = self.nano.device_enumerate() {
            self.wheel.error = Some(e);
            return;
        }
        match self.nano.device_exchange(&diagnostic::loader_request(1)) {
            Ok(reply) if reply[1] == 0x85 && diagnostic::decode(&reply, 1).is_some() => {
                self.mute();
                self.wheel.loader_flash_until =
                    Some(Instant::now() + Duration::from_millis(FLASH_MS));
            }
            _ => self.wheel.error = Some("Loader rejected".into()),
        }
    }
}

impl Snapshot {
    pub(super) fn paint(&mut self, engine: &mut Engine<impl AudioSink>) {
        if self.error.is_none() {
            self.error = engine.wheel.error.take();
        }
        let overlay = if self.halted || self.error.is_some() {
            engine.wheel.loader.cancel();
            None
        } else if let Some(until) = engine.wheel.loader_flash_until {
            if Instant::now() >= until {
                self.pixels.fill(0);
                self.halted = true;
                engine.halted = true;
                return;
            }
            Some((WheelStage::EnteringLoader, 21))
        } else {
            engine.wheel.loader.preview(engine.ms())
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
            e.advance_loader(None);
        }
        assert!(e.wheel.error.is_none(), "{:?}", e.wheel.error);
    }

    #[test]
    fn unsupported_guest_never_flashes_or_retries() {
        let mut image = super::super::tests::minimal_firmware();
        // Sleep while the clock advances. This guest never answers USB.
        image[0x400..0x402].copy_from_slice(&[0x30, 0xbf]); // WFI
        let nano = Nano::load(&image).unwrap();
        let mut e = Engine::new(nano, Instant::now(), NanoSound::default());
        e.wheel.loader.begin(Gesture::Loader, 0);
        e.nano.run(37_000_000).unwrap();
        e.advance_loader(None);
        assert!(e.wheel.error.take().is_some());
        e.advance_loader(Some(Gesture::Loader));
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
        // A nonblank panel can still be halfway through the first OLED
        // transfer. Wait for all pages and the modeled battery conversion.
        let mut ui = opendac::ui::Ui::nano();
        ui.enable_music();
        ui.enable_usb();
        ui.set_battery(opendac::battery::Battery {
            supply: opendac::battery::Supply::Battery,
            level: Some(3),
            percent: None,
            low: false,
        });
        let mut home = Framebuffer::default();
        ui.render(&mut home);
        for _ in 0..60 {
            advance(&mut e, 10);
            if opendac::device_protocol::framebuffer(e.nano.frame()) == home {
                return e;
            }
        }
        panic!("complete Home frame missing after 600 ms");
    }

    fn assert_native_preview(e: &mut Engine<NanoSound>, stage: WheelStage) {
        let mut s = Snapshot::new([0; 512]);
        s.paint(e);
        assert_eq!(s.overlay, None);
        assert_eq!(&s.pixels, e.nano.frame());
        let mut frame = Framebuffer::default();
        draw_wheel_hold(&mut frame, stage, 0);
        // The first three OLED pages contain the icon and text. Progress
        // varies with the last guest redraw and occupies the fourth page.
        for y in 0..24 {
            for x in 0..128 {
                assert_eq!(
                    s.pixels[y / 8 * 128 + x] & (1 << (y % 8)) != 0,
                    frame.pixel(x, y),
                    "{stage:?} at ({x}, {y})"
                );
            }
        }
    }

    #[test]
    #[ignore = "requires linked player"]
    fn linked_loader_acceptance() {
        let mut e = player();
        e.input(Loader(true));
        advance(&mut e, 1496);
        assert!(!e.wheel.terminal());
        advance(&mut e, 400);
        assert!(e.wheel.terminal());
        let mut s = Snapshot::new([0; 512]);
        s.paint(&mut e);
        assert_eq!(s.overlay, Some((WheelStage::EnteringLoader, 21)));
        e.wheel.loader_flash_until = Some(Instant::now());
        s.paint(&mut e);
        assert_eq!(s.pixels, [0; 512]);
        assert!(e.halted);
    }

    #[test]
    #[ignore = "requires linked v0.5.9 player"]
    fn linked_wheel_cancel_restores_post_back_view() {
        let mut e = player();
        let home = *e.nano.frame();
        e.input(Button(Event::Select));
        advance(&mut e, 350);
        assert_ne!(e.nano.frame(), &home);
        e.input(Button(Event::WheelPress));
        advance(&mut e, 900);
        assert_eq!(e.nano.frame(), &home);
        advance(&mut e, 850);
        assert_native_preview(&mut e, WheelStage::Shutdown);
        e.input(Button(Event::WheelRelease));
        advance(&mut e, 400);
        assert_eq!(e.nano.frame(), &home);
        assert!(e.nano.wheel_since_us().is_none());

        e.input(Button(Event::WheelPress));
        advance(&mut e, 2800);
        assert_native_preview(&mut e, WheelStage::Shutdown);
        e.input(Cancel);
        advance(&mut e, 400);
        assert!(e.nano.wheel_since_us().is_none());
        assert_eq!(e.nano.frame(), &home);
    }

    #[test]
    #[ignore = "requires linked v0.5.9 player"]
    fn linked_loader_cancel_allows_wheel_shutdown_preview() {
        let mut e = player();
        e.input(Loader(true));
        advance(&mut e, 1400);
        e.input(Cancel);
        e.input(Button(Event::WheelPress));
        advance(&mut e, 1750);
        assert_native_preview(&mut e, WheelStage::Shutdown);
        e.input(Button(Event::WheelRelease));
        advance(&mut e, 400);
        assert!(e.nano.wheel_since_us().is_none());
        assert_ne!(e.nano.frame(), &[0; 512]);
        assert!(!e.wheel.terminal());
    }

    #[test]
    #[ignore = "requires linked v0.5.9 player"]
    fn linked_wheel_shutdown_stays_blank_on_fresh_click() {
        let mut e = player();
        e.input(Button(Event::WheelPress));
        advance(&mut e, 2850);
        assert_native_preview(&mut e, WheelStage::Shutdown);
        advance(&mut e, 600);
        assert_eq!(e.nano.frame(), &[0; 512]);
        assert!(e.nano.wheel_since_us().is_some());
        assert!(!e.wheel.terminal());
        e.input(Button(Event::WheelRelease));
        advance(&mut e, 100);
        e.input(Button(Event::WheelPress));
        advance(&mut e, 60);
        e.input(Button(Event::WheelRelease));
        advance(&mut e, 300);
        assert!(!e.wheel.pressed);
        assert_eq!(e.nano.frame(), &[0; 512]);
    }
}
