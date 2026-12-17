//! Allocation-free 48 kHz stereo PCM and bounded polled I²S TX service.

pub mod control;
pub mod dma;
pub mod hardware;
pub mod music;

use crate::audio::{Frame, expand};
use echolab::{
    SAMPLE_RATE,
    signal::{Generator, Signal},
};

pub const FIFO_WORDS: usize = 32;
pub const MAX_SERVICE_FRAMES: usize = 4;
pub const FADE_FRAMES: u32 = SAMPLE_RATE / 100;
const TAIL_FRAMES: usize = FIFO_WORDS / 2;
// Leave one service interval plus a stereo pair of silence as headroom.
const DRAIN_WORDS: usize = MAX_SERVICE_FRAMES * 2 + 2;

struct Take {
    signal: Signal,
    generator: Generator,
    next_cycle: Option<Generator>,
    position: u32,
    stop_left: Option<u32>,
}

impl Take {
    fn periodic(&self) -> bool {
        !matches!(
            self.signal,
            Signal::White | Signal::Pink | Signal::Brown | Signal::Linear | Signal::Log
        )
    }

    fn render_frame(&mut self) -> Frame {
        let mut frame = [[0; 2]];
        self.generator.render(&mut frame);

        // Integer-Hz oscillators repeat at one second. Advance a fresh
        // generator through its initial fade while the current one is at
        // the same phase and full gain. Switch after the replacement fade.
        if self.periodic() && self.position >= SAMPLE_RATE && self.stop_left.is_none() {
            let next = self
                .next_cycle
                .get_or_insert_with(|| Generator::new(self.signal).unwrap());
            next.render(&mut [[0; 2]]);
        }
        self.position += 1;
        if self.position == SAMPLE_RATE + FADE_FRAMES
            && self.stop_left.is_none()
            && let Some(next) = self.next_cycle.take()
        {
            self.generator = next;
            self.position = FADE_FRAMES;
        }

        frame[0].map(|sample| {
            // Match the board PCM pipeline's one-eighth digital gain.
            let sample = sample / 8;
            match self.stop_left {
                Some(left) => (i32::from(sample) * (left - 1) as i32 / FADE_FRAMES as i32) as i16,
                None => sample,
            }
        })
    }
}

/// Stereo PCM source. Oscillators and channel checks sustain until stopped.
/// Noise and sweeps play one take at the shared generator's duration.
#[derive(Default)]
pub struct Pcm {
    take: Option<Take>,
}

impl Pcm {
    pub const fn new() -> Self {
        Self { take: None }
    }

    /// Select a signal when idle. Invalid pitches leave the source idle.
    pub fn start(&mut self, signal: Signal) -> bool {
        if self.take.is_some() {
            return false;
        }
        let Some(generator) = Generator::new(signal) else {
            return false;
        };
        self.take = Some(Take {
            signal,
            generator,
            next_cycle: None,
            position: 0,
            stop_left: None,
        });
        true
    }

    /// Finish with a 10 ms fade, or cancel if no PCM has been rendered.
    pub fn stop(&mut self) {
        let Some(take) = &mut self.take else {
            return;
        };
        if take.position == 0 {
            self.take = None;
        } else if take.stop_left.is_none()
            && (take.periodic() || take.signal.frames() - take.position > FADE_FRAMES)
        {
            take.stop_left = Some(FADE_FRAMES);
        }
    }

    /// Yield one frame, including the zero at the end of a fade.
    pub fn next_frame(&mut self) -> Option<Frame> {
        let take = self.take.as_mut()?;
        let frame = take.render_frame();
        let finished = match &mut take.stop_left {
            Some(left) => {
                *left -= 1;
                *left == 0
            }
            None => !take.periodic() && take.position == take.signal.frames(),
        };
        if finished {
            self.take = None;
        }
        Some(frame)
    }

    /// Fill an arbitrary PCM slice and return the count before zero padding.
    pub fn fill(&mut self, out: &mut [Frame]) -> usize {
        for (index, frame) in out.iter_mut().enumerate() {
            let Some(sample) = self.next_frame() else {
                out[index..].fill([0; 2]);
                return index;
            };
            *frame = sample;
        }
        out.len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    /// Occupancy in individual 32-bit channel words.
    pub words: usize,
    /// Latched transmitter underrun since the last halt.
    pub underrun: bool,
}

/// Exclusive access to an already configured 32-word, 48 kHz stereo FIFO.
/// Methods must return promptly. The transmitter may consume words between
/// calls, and only this service may add words. Initially TX is halted, the
/// FIFO is empty, and underrun is clear.
pub trait Fifo {
    type Error;

    fn status(&mut self) -> Result<Status, Self::Error>;
    /// Write the left slot followed by the right slot. Service reserves both
    /// words before this call. On failure, halt also discards any partial pair.
    fn write_frame(&mut self, slots: [u32; 2]) -> Result<(), Self::Error>;
    fn start(&mut self) -> Result<(), Self::Error>;
    /// Optionally arm a deadline for graceful stop. Repeated requests may
    /// arrive during the same fade or drain and must preserve that deadline.
    fn request_stop(&mut self) {}
    /// Stop TX, discard queued words, and clear underrun. Must also work
    /// after a failed start or partial write.
    fn halt(&mut self) -> Result<(), Self::Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Stopped,
    Priming,
    Running,
    Draining,
    Fault,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fault<E> {
    Underrun,
    InvalidLevel(usize),
    Fifo(E),
}

fn fifo_words<F: Fifo>(fifo: &mut F, priming: bool) -> Result<usize, Fault<F::Error>> {
    let Status { words, underrun } = fifo.status().map_err(Fault::Fifo)?;
    if words > FIFO_WORDS || (priming && words % 2 != 0) {
        return Err(Fault::InvalidLevel(words));
    }
    if underrun || (!priming && words == 0) {
        return Err(Fault::Underrun);
    }
    Ok(words)
}

#[derive(Debug, PartialEq, Eq)]
pub struct ServiceError<E> {
    pub fault: Fault<E>,
    /// A second failure while attempting to halt after the primary fault.
    pub cleanup_error: Option<E>,
}

/// Start and stop a selected signal without owning any clock or codec setup.
pub struct Stream<F> {
    fifo: F,
    pcm: Pcm,
    state: State,
    tail: usize,
}

impl<F: Fifo> Stream<F> {
    pub const fn new(fifo: F) -> Self {
        Self {
            fifo,
            pcm: Pcm::new(),
            state: State::Stopped,
            tail: 0,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Arm the selected signal. Service primes with silence before starting TX.
    pub fn start(&mut self, signal: Signal) -> bool {
        if self.state != State::Stopped || !self.pcm.start(signal) {
            return false;
        }
        self.tail = 0;
        self.state = State::Priming;
        true
    }

    /// Cancel priming, or request a fade followed by a silent drain. Keep
    /// polling until stopped. Repeated requests preserve the current fade.
    pub fn stop(&mut self) -> Result<(), F::Error> {
        if self.state == State::Priming {
            return self.abort();
        }
        if matches!(self.state, State::Running | State::Draining) {
            self.fifo.request_stop();
        }
        self.pcm.stop();
        Ok(())
    }

    /// Immediately halt and discard the source. Also acknowledges a fault
    /// once halt succeeds.
    pub fn abort(&mut self) -> Result<(), F::Error> {
        if self.state == State::Stopped {
            return Ok(());
        }
        self.pcm = Pcm::new();
        self.state = State::Fault;
        self.fifo.halt()?;
        self.state = State::Stopped;
        Ok(())
    }

    /// Poll once. Return the number of complete frames queued, capped by
    /// both the caller's budget and MAX_SERVICE_FRAMES.
    pub fn service(&mut self, budget: usize) -> Result<usize, ServiceError<F::Error>> {
        match self.advance(budget.min(MAX_SERVICE_FRAMES)) {
            Ok(frames) => Ok(frames),
            Err(fault) => {
                self.pcm = Pcm::new();
                self.state = State::Fault;
                let cleanup_error = self.fifo.halt().err();
                Err(ServiceError {
                    fault,
                    cleanup_error,
                })
            }
        }
    }

    fn advance(&mut self, budget: usize) -> Result<usize, Fault<F::Error>> {
        if matches!(self.state, State::Stopped | State::Fault) {
            return Ok(0);
        }
        let words = fifo_words(&mut self.fifo, self.state == State::Priming)?;
        if self.state == State::Draining {
            // The remaining FIFO and shift-register data are already silence.
            // Stop before intentionally running an active transmitter empty.
            if words <= DRAIN_WORDS {
                self.abort().map_err(Fault::Fifo)?;
            }
            return Ok(0);
        }

        let room = (FIFO_WORDS - words) / 2;
        let mut queued = 0;
        for _ in 0..room.min(budget) {
            let frame = if self.state == State::Priming {
                [0; 2]
            } else if let Some(frame) = self.pcm.next_frame() {
                frame
            } else {
                if self.tail == 0 {
                    self.fifo.request_stop();
                }
                self.tail += 1;
                [0; 2]
            };
            self.fifo.write_frame(expand(frame)).map_err(Fault::Fifo)?;
            queued += 1;
            if self.tail == TAIL_FRAMES {
                self.state = State::Draining;
                break;
            }
        }
        if self.state == State::Priming && queued == room {
            self.fifo.start().map_err(Fault::Fifo)?;
            self.state = State::Running;
        }
        Ok(queued)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echolab::Tone;

    #[derive(Default)]
    struct Mock {
        slots: [[u32; 2]; FIFO_WORDS / 2],
        head: usize,
        words: usize,
        underrun: bool,
        started: bool,
        starts: usize,
        halts: usize,
        reads: usize,
        fail_write: bool,
        fail_halt: bool,
    }

    impl Mock {
        fn pop_word(&mut self) -> u32 {
            assert!(self.started && self.words > 0);
            let word = self.slots[self.head / 2][self.head % 2];
            self.head = (self.head + 1) % FIFO_WORDS;
            self.words -= 1;
            word
        }

        fn pop_frame(&mut self) -> [u32; 2] {
            [self.pop_word(), self.pop_word()]
        }
    }

    impl Fifo for Mock {
        type Error = &'static str;

        fn status(&mut self) -> Result<Status, Self::Error> {
            self.reads += 1;
            Ok(Status {
                words: self.words,
                underrun: self.underrun,
            })
        }

        fn write_frame(&mut self, slots: [u32; 2]) -> Result<(), Self::Error> {
            assert!(self.words <= FIFO_WORDS - 2);
            let tail = (self.head + self.words) % FIFO_WORDS;
            assert_eq!(tail % 2, 0);
            self.slots[tail / 2] = slots;
            self.words += 2;
            if self.fail_write {
                return Err("write");
            }
            Ok(())
        }

        fn start(&mut self) -> Result<(), Self::Error> {
            assert_eq!(self.words, FIFO_WORDS);
            assert!(!self.started);
            self.started = true;
            self.starts += 1;
            Ok(())
        }

        fn halt(&mut self) -> Result<(), Self::Error> {
            self.halts += 1;
            if self.fail_halt {
                return Err("halt");
            }
            self.started = false;
            self.head = 0;
            self.words = 0;
            self.underrun = false;
            Ok(())
        }
    }

    fn prime(stream: &mut Stream<Mock>, signal: Signal) {
        assert!(stream.start(signal));
        for _ in 0..4 {
            assert_eq!(stream.state(), State::Priming);
            assert_eq!(stream.service(usize::MAX), Ok(4));
        }
        assert_eq!(stream.state(), State::Running);
        assert_eq!(stream.fifo.starts, 1);
    }

    #[test]
    fn sustained_sine_matches_reference_through_fifo_and_cycle_rollovers() {
        for hz in [1000, 441] {
            let mut stream = Stream::new(Mock::default());
            prime(&mut stream, Signal::Sine(hz));
            assert_eq!(stream.service(4), Ok(0));
            let mut tone = Tone::new(hz).unwrap();
            for frame in 0..(4 * SAMPLE_RATE + 16) {
                let actual = stream.fifo.pop_frame();
                if frame < 16 {
                    assert_eq!(actual, [0; 2]);
                } else {
                    let mut reference = [0];
                    tone.render(&mut reference);
                    let gain = (frame - 16).min(FADE_FRAMES) as i32;
                    let faded = i32::from(reference[0]) * gain / FADE_FRAMES as i32;
                    assert_eq!(actual, expand([(faded / 8) as i16; 2]), "frame {frame}");
                }
                assert_eq!(stream.service(1), Ok(1));
            }
            assert_eq!(stream.fifo.reads, (4 * SAMPLE_RATE + 21) as usize);
            assert_eq!(stream.state(), State::Running);
        }
    }

    #[test]
    fn stop_during_cycle_rollover_keeps_phase_and_fades_only_once() {
        let mut pcm = Pcm::new();
        let mut reference = Generator::new(Signal::AntiPhase).unwrap();
        assert!(!pcm.start(Signal::Square(19)));
        assert!(pcm.start(Signal::AntiPhase));
        assert!(!pcm.start(Signal::White));
        for _ in 0..SAMPLE_RATE + 137 {
            pcm.next_frame().unwrap();
            reference.render(&mut [[0; 2]]);
        }
        for left in (0..FADE_FRAMES).rev() {
            pcm.stop();
            let mut raw = [[0; 2]];
            reference.render(&mut raw);
            let expected = raw[0].map(|s| (i32::from(s / 8) * left as i32 / 480) as i16);
            assert_eq!(pcm.next_frame(), Some(expected));
        }
        assert_eq!(pcm.next_frame(), None);
        assert!(pcm.start(Signal::White));
        let mut out = [[7; 2]; 97];
        for _ in 0..Signal::White.frames() / out.len() as u32 {
            assert_eq!(pcm.fill(&mut out), out.len());
        }
        let last = Signal::White.frames() as usize % out.len();
        assert_eq!(pcm.fill(&mut out), last);
        assert!(out[last - 1..].iter().all(|&frame| frame == [0; 2]));
        assert_eq!(pcm.fill(&mut out), 0);
    }

    #[test]
    fn muted_burst_envelope_and_signed_slot_scaling() {
        let mut pcm = Pcm::new();
        assert!(pcm.start(Signal::Sine(1000)));
        let mut tone = Tone::new(1000).unwrap();
        let mut peak = 0;
        for index in 0..4800 {
            if index == 4320 {
                pcm.stop();
            }
            let mut raw = [0];
            tone.render(&mut raw);
            let onset_gain = index.min(480);
            let stop_gain = (4799 - index).min(480);
            let sample = (i32::from(raw[0]) * onset_gain / 480 / 8) * stop_gain / 480;
            let slots = pcm.next_frame().unwrap().map(|s| i32::from(s) * 512);
            assert_eq!(slots, [sample * 512; 2]);
            peak = peak.max(slots[0].abs());
        }
        assert_eq!(peak, 209_408);
        assert_eq!(pcm.next_frame(), None);
    }

    #[test]
    fn odd_room_budget_stop_and_silent_drain() {
        let mut stream = Stream::new(Mock::default());
        prime(&mut stream, Signal::Right);
        assert_eq!(stream.fifo.pop_word(), 0);
        assert_eq!(stream.service(usize::MAX), Ok(0));
        assert_eq!(stream.fifo.pop_word(), 0);
        assert_eq!(stream.service(0), Ok(0));
        assert_eq!(stream.service(usize::MAX), Ok(1));

        for _ in 0..128 {
            for _ in 0..4 {
                assert_eq!(stream.fifo.pop_frame()[0], 0);
            }
            assert_eq!(stream.service(4), Ok(4));
        }
        stream.stop().unwrap();
        let mut queued = 0;
        while stream.state() == State::Running {
            for _ in 0..4 {
                assert_eq!(stream.fifo.pop_frame()[0], 0);
            }
            stream.stop().unwrap();
            queued += stream.service(4).unwrap();
            assert!(queued <= FADE_FRAMES as usize + TAIL_FRAMES);
        }
        assert_eq!(queued, FADE_FRAMES as usize + TAIL_FRAMES);
        assert_eq!(stream.state(), State::Draining);
        assert_eq!(stream.service(usize::MAX), Ok(0));
        assert_eq!(stream.state(), State::Draining);
        while stream.fifo.words > DRAIN_WORDS {
            assert_eq!(stream.fifo.pop_frame(), [0; 2]);
        }
        assert_eq!(stream.service(0), Ok(0));
        assert_eq!(stream.state(), State::Stopped);
        assert_eq!(stream.fifo.halts, 1);
    }

    #[test]
    fn cancelling_priming_and_faults_halt_before_restart() {
        let mut stream = Stream::new(Mock::default());
        assert!(stream.start(Signal::White));
        assert_eq!(stream.service(1), Ok(1));
        stream.stop().unwrap();
        assert_eq!(stream.fifo.starts, 0);
        assert_eq!(stream.fifo.words, 0);

        prime(&mut stream, Signal::Sine(1000));
        for fault in [Fault::Underrun, Fault::Underrun, Fault::InvalidLevel(33)] {
            match fault {
                Fault::Underrun if stream.fifo.starts == 1 => stream.fifo.words = 0,
                Fault::Underrun => stream.fifo.underrun = true,
                Fault::InvalidLevel(words) => stream.fifo.words = words,
                Fault::Fifo(_) => unreachable!(),
            }
            assert_eq!(
                stream.service(4),
                Err(ServiceError {
                    fault,
                    cleanup_error: None
                })
            );
            assert_eq!(stream.state(), State::Fault);
            assert_eq!(stream.service(4), Ok(0));
            assert!(!stream.start(Signal::Right));
            stream.abort().unwrap();
            assert!(stream.start(Signal::Right));
            for _ in 0..4 {
                assert_eq!(stream.service(4), Ok(4));
            }
        }
        stream.fifo.pop_frame();
        stream.fifo.fail_write = true;
        stream.fifo.fail_halt = true;
        assert_eq!(
            stream.service(4),
            Err(ServiceError {
                fault: Fault::Fifo("write"),
                cleanup_error: Some("halt")
            })
        );
        assert_eq!(stream.state(), State::Fault);
        assert_eq!(stream.abort(), Err("halt"));
        stream.fifo.fail_halt = false;
        stream.abort().unwrap();
        assert_eq!(stream.state(), State::Stopped);
        assert_eq!(stream.fifo.words, 0);
    }
}
