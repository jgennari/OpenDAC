//! Route shared UI events to a polled board stream.

use opendac::{
    signal::Signal,
    ui::{Event, Ui},
};

use super::{Fifo, ServiceError, State, Stream};

/// Generated-signal playback for both USB control and physical controls.
/// The caller owns the UI, display, and transmitter configuration.
pub struct Playback<F> {
    stream: Stream<F>,
    active: Option<Signal>,
    pending: Option<Signal>,
}

impl<F: Fifo> Playback<F> {
    pub const fn new(fifo: F) -> Self {
        Self {
            stream: Stream::new(fifo),
            active: None,
            pending: None,
        }
    }

    /// Transmitter state. A pending play is armed on the next eligible poll.
    pub fn state(&self) -> State {
        self.stream.state()
    }

    /// Apply one physical event or the event returned by `device_protocol::serve`.
    /// Route every event through here so Play is consumed in the same call.
    pub fn input(&mut self, ui: &mut Ui, event: Event) -> Result<(), F::Error> {
        let Some(event) = ui.wheel_input(event) else {
            return Ok(());
        };
        let event = ui.rocker_event(event);
        let tuning = ui.tunes_in_place(event);
        let asleep = ui.asleep();
        let hz = ui.hz();
        // Discard a request left by a caller that previously drove Ui directly.
        ui.take_play();
        ui.input(event);
        let play = ui.take_play();

        if asleep {
            return Ok(());
        }
        let selected = self.pending.or(self.active);
        if let Some(signal) = play {
            if selected.is_some() {
                self.stop()?;
            } else if self.state() != State::Fault {
                self.pending = Some(signal);
            }
        } else if tuning {
            if hz != ui.hz() {
                let replacement = match selected {
                    Some(Signal::Sine(_)) => Signal::Sine(ui.hz()),
                    Some(Signal::Square(_)) => Signal::Square(ui.hz()),
                    Some(Signal::Triangle(_)) => Signal::Triangle(ui.hz()),
                    Some(Signal::Saw(_)) => Signal::Saw(ui.hz()),
                    _ => return Ok(()),
                };
                self.stop()?;
                self.pending = Some(replacement);
            }
        } else if !matches!(event, Event::Play | Event::Export | Event::Rotate(0)) {
            self.stop()?;
        }
        Ok(())
    }

    /// Advance UI timers and cancel playback when the screen sleeps.
    pub fn tick(&mut self, ui: &mut Ui, elapsed_ms: u32) -> Result<(), F::Error> {
        ui.tick(elapsed_ms);
        if ui.asleep() {
            self.stop()?;
        }
        Ok(())
    }

    /// Cancel queued playback and request a fade or cancel priming.
    pub fn stop(&mut self) -> Result<(), F::Error> {
        self.pending = None;
        self.active = None;
        self.stream.stop()
    }

    /// Discard queued playback and halt immediately, including fault recovery.
    pub fn abort(&mut self) -> Result<(), F::Error> {
        self.pending = None;
        self.active = None;
        self.stream.abort()
    }

    /// Poll the FIFO once, with the same frame budget as `Stream::service`.
    /// A replacement waits for the previous take to fade and drain.
    pub fn service(&mut self, budget: usize) -> Result<usize, ServiceError<F::Error>> {
        if self.state() == State::Stopped
            && let Some(signal) = self.pending.take()
            && self.stream.start(signal)
        {
            self.active = Some(signal);
        }
        let result = self.stream.service(budget);
        if matches!(self.state(), State::Stopped | State::Fault) {
            self.active = None;
        }
        if result.is_err() {
            self.pending = None;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::collections::VecDeque;

    use opendac::{SAMPLE_RATE, Tone, device_protocol, ui::Framebuffer};

    use super::*;
    use crate::{
        audio::expand,
        stream::{FADE_FRAMES, FIFO_WORDS, Fault, MAX_SERVICE_FRAMES, Status},
    };

    const CAPACITY: usize = FIFO_WORDS / 2;

    #[derive(Default)]
    struct MockFifo {
        frames: VecDeque<[u32; 2]>,
        starts: usize,
        running: bool,
    }

    impl Fifo for MockFifo {
        type Error = core::convert::Infallible;

        fn status(&mut self) -> Result<Status, Self::Error> {
            Ok(Status {
                words: 2 * self.frames.len(),
                underrun: false,
            })
        }

        fn write_frame(&mut self, slots: [u32; 2]) -> Result<(), Self::Error> {
            assert!(self.frames.len() < CAPACITY);
            self.frames.push_back(slots);
            Ok(())
        }

        fn start(&mut self) -> Result<(), Self::Error> {
            assert!(!self.running);
            assert_eq!(self.frames.len(), CAPACITY);
            self.running = true;
            self.starts += 1;
            Ok(())
        }

        fn halt(&mut self) -> Result<(), Self::Error> {
            self.running = false;
            self.frames.clear();
            Ok(())
        }
    }

    fn device_input(player: &mut Playback<MockFifo>, ui: &mut Ui, seq: u16, event: Event) {
        let request = device_protocol::request(seq, device_protocol::Command::Input(event));
        let (response, event) = device_protocol::serve(&request, &Framebuffer::default(), 0, 0);
        assert_eq!(
            device_protocol::reply(&response, seq),
            Some(device_protocol::Reply::Ack)
        );
        player.input(ui, event.unwrap()).unwrap();
        assert_eq!(ui.take_play(), None);
    }

    fn prime(player: &mut Playback<MockFifo>) {
        for _ in 0..CAPACITY / MAX_SERVICE_FRAMES {
            assert_eq!(player.service(usize::MAX), Ok(MAX_SERVICE_FRAMES));
        }
        assert_eq!(player.state(), State::Running);
    }

    fn check_sine(player: &mut Playback<MockFifo>, hz: u32, frames: u32) {
        let mut tone = Tone::new(hz).unwrap();
        for i in 0..frames + CAPACITY as u32 {
            let expected = if i < CAPACITY as u32 {
                [0; 2]
            } else {
                let mut raw = [0];
                tone.render(&mut raw);
                let gain = (i - CAPACITY as u32).min(FADE_FRAMES) as i32;
                let sample = i32::from(raw[0]) * gain / FADE_FRAMES as i32 / 8;
                expand([sample as i16; 2])
            };
            assert_eq!(
                player.stream.fifo.frames.pop_front(),
                Some(expected),
                "frame {i}"
            );
            assert_eq!(player.service(1), Ok(1));
        }
    }

    fn drain(player: &mut Playback<MockFifo>) {
        // Bound the mock clock as well as the service work per poll.
        for _ in 0..FADE_FRAMES as usize + 2 * CAPACITY {
            if player.state() == State::Stopped {
                assert!(!player.stream.fifo.running);
                assert!(player.stream.fifo.frames.is_empty());
                return;
            }
            let slot = player.stream.fifo.frames.pop_front().unwrap();
            if player.state() == State::Draining {
                assert_eq!(slot, [0; 2]);
            }
            assert!(player.service(1).unwrap() <= 1);
        }
        panic!("stream did not stop");
    }

    #[test]
    fn usb_control_play_reaches_sustained_pcm_then_physical_retune_and_usb_stop() {
        let mut player = Playback::new(MockFifo::default());
        let mut ui = crate::test_ui::sine_tone_card();
        device_input(&mut player, &mut ui, 1, Event::Select);
        device_input(&mut player, &mut ui, 2, Event::Next);
        assert_eq!(ui.hz(), 1000);
        assert_eq!(player.service(usize::MAX), Ok(0));

        device_input(&mut player, &mut ui, 3, Event::Play);
        prime(&mut player);
        check_sine(&mut player, 1000, 2 * SAMPLE_RATE + 1);

        player.input(&mut ui, Event::Next).unwrap();
        assert_eq!(ui.hz(), 2000);
        drain(&mut player);
        prime(&mut player);
        check_sine(&mut player, 2000, FADE_FRAMES * 2);

        device_input(&mut player, &mut ui, 4, Event::Play);
        drain(&mut player);
        assert_eq!(player.service(usize::MAX), Ok(0));
        assert_eq!(player.stream.fifo.starts, 2);
    }

    #[test]
    fn navigation_stop_and_fault_discard_pending_play() {
        let mut player = Playback::new(MockFifo::default());
        let mut ui = crate::test_ui::sine_tone_card();
        ui.input(Event::Play); // A request from before the playback adapter took over.
        player.input(&mut ui, Event::Next).unwrap(); // Move to the next tool.
        assert_eq!(ui.hz(), 440);
        assert_eq!(player.service(usize::MAX), Ok(0));

        player.input(&mut ui, Event::Previous).unwrap();
        player.input(&mut ui, Event::Select).unwrap();
        player.input(&mut ui, Event::Play).unwrap();
        assert_eq!(player.service(1), Ok(1));
        player.input(&mut ui, Event::Play).unwrap(); // Cancel while priming.
        assert_eq!(player.service(usize::MAX), Ok(0));
        assert_eq!(player.stream.fifo.starts, 0);

        player.input(&mut ui, Event::Play).unwrap();
        prime(&mut player);
        check_sine(&mut player, 440, FADE_FRAMES);
        player.input(&mut ui, Event::Next).unwrap(); // Queues a replacement.
        player.input(&mut ui, Event::Back).unwrap();
        drain(&mut player);
        assert_eq!(player.service(usize::MAX), Ok(0));
        assert_eq!(player.stream.fifo.starts, 1);

        player.input(&mut ui, Event::Play).unwrap();
        prime(&mut player);
        player.input(&mut ui, Event::Play).unwrap();
        player.input(&mut ui, Event::Play).unwrap(); // Queue during fade/drain.
        player.stream.fifo.frames.clear();
        assert_eq!(player.service(1).unwrap_err().fault, Fault::Underrun);
        player.input(&mut ui, Event::Play).unwrap();
        player.abort().unwrap();
        assert_eq!(player.service(usize::MAX), Ok(0));
        assert_eq!(player.stream.fifo.starts, 2);
    }

    #[test]
    fn timeout_cancels_play_and_the_first_input_only_wakes() {
        let mut player = Playback::new(MockFifo::default());
        let mut ui = crate::test_ui::timeout_editor();
        for event in [Event::Back, Event::Back, Event::Previous, Event::Select] {
            player.input(&mut ui, event).unwrap();
        }
        player.input(&mut ui, Event::Play).unwrap();
        assert_eq!(player.pending, Some(Signal::Sine(440)));

        player.tick(&mut ui, 15_000).unwrap();
        assert!(ui.asleep());
        player.input(&mut ui, Event::Play).unwrap();
        assert!(!ui.asleep());
        assert_eq!(player.service(usize::MAX), Ok(0));
        assert_eq!(player.stream.fifo.starts, 0);
    }
}
