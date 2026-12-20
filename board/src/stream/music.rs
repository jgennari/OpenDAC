//! Foreground PCM16 output for a clocked, muted, polled I²S route.

use crate::audio::Frame;

use super::{
    DRAIN_WORDS, FADE_FRAMES, FIFO_WORDS, Fault, Fifo, MAX_SERVICE_FRAMES, State, TAIL_FRAMES,
};

pub const BLOCK_FRAMES: usize = 128;
pub const DEFAULT_VOLUME: u8 = 15;
pub type Blocks = [[Frame; BLOCK_FRAMES]; 2];

// Match the production Bench digital ceiling (one quarter of slot full scale).
const SLOT_SHIFT: u32 = 14;
const GAIN_ONE: i32 = 1 << 15;
// Use the production Bench release length when leaving a sample abruptly.
const RELEASE_FRAMES: i32 = 64;

#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    Tx(Fault<E>),
    /// The producer has not published another block or signaled EOF.
    Starved,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ServiceError<E> {
    pub fault: Error<E>,
    pub cleanup_error: Option<E>,
}

pub struct Gain {
    current: i32,
    initial: i32,
    target: i32,
    elapsed: u32,
}

impl Gain {
    pub const fn new(percent: u8) -> Self {
        Self {
            current: 0,
            initial: 0,
            target: percent as i32 * GAIN_ONE / 100,
            elapsed: 0,
        }
    }

    pub fn set(&mut self, percent: u8) {
        let target = i32::from(percent.min(100)) * GAIN_ONE / 100;
        if target != self.target {
            self.initial = self.current;
            self.target = target;
            self.elapsed = 0;
        }
    }

    pub fn restart(&mut self) {
        self.current = 0;
        self.initial = 0;
        self.elapsed = 0;
    }

    #[inline]
    pub fn apply(&mut self, frame: Frame) -> Frame {
        if self.elapsed < FADE_FRAMES {
            self.advance();
        }
        let gain = self.current;
        frame.map(|sample| (i32::from(sample) * gain / GAIN_ONE) as i16)
    }

    #[inline(never)]
    fn advance(&mut self) {
        self.elapsed += 1;
        self.current =
            self.initial + (self.target - self.initial) * self.elapsed as i32 / FADE_FRAMES as i32;
    }
}

/// An unpublished block lent exclusively to the producer. Dropping the loan
/// leaves it unpublished. Publish only the count returned by the decoder.
pub struct WriteBlock<'a> {
    samples: &'a mut [Frame; BLOCK_FRAMES],
    length: &'a mut usize,
    eof: &'a mut bool,
}

impl WriteBlock<'_> {
    pub fn samples(&mut self) -> &mut [Frame; BLOCK_FRAMES] {
        self.samples
    }

    /// Publish a valid prefix. An empty final block records EOF.
    /// Invalid counts leave the block unpublished.
    #[must_use]
    pub fn publish(self, count: usize, last: bool) -> bool {
        if count > BLOCK_FRAMES || (count == 0 && !last) {
            return false;
        }
        *self.length = count;
        *self.eof = last;
        true
    }
}

/// Owns the FIFO and exclusively borrows its two PCM16 backing blocks.
/// The scheduler owns all decoding, codec, clock and pad transitions.
pub struct Output<'a, F: Fifo> {
    fifo: F,
    blocks: &'a mut Blocks,
    lengths: [usize; 2],
    read_slot: usize,
    offset: usize,
    eof: bool,
    finished: bool,
    state: State,
    paused: bool,
    gain: Gain,
    last: Frame,
    release_left: i32,
    tail: usize,
}

impl<'a, F: Fifo> Output<'a, F> {
    pub const fn new(fifo: F, blocks: &'a mut Blocks) -> Self {
        Self {
            fifo,
            blocks,
            lengths: [0; 2],
            read_slot: 0,
            offset: 0,
            eof: false,
            finished: false,
            state: State::Stopped,
            paused: false,
            gain: Gain::new(DEFAULT_VOLUME),
            last: [0; 2],
            release_left: 0,
            tail: 0,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// True after a natural EOF and confirmed FIFO halt, until abort resets it.
    pub fn finished(&self) -> bool {
        self.finished
    }

    pub fn ready_frames(&self) -> usize {
        self.lengths[0] + self.lengths[1] - self.offset
    }

    pub fn write_block(&mut self) -> Option<WriteBlock<'_>> {
        if self.eof || self.paused || self.state == State::Fault {
            return None;
        }
        let slot = self.read_slot ^ usize::from(self.lengths[self.read_slot] != 0);
        if self.lengths[slot] != 0 {
            return None;
        }
        Some(WriteBlock {
            samples: &mut self.blocks[slot],
            length: &mut self.lengths[slot],
            eof: &mut self.eof,
        })
    }

    /// Begin silent FIFO priming after at least one block or EOF is published.
    pub fn start(&mut self) -> bool {
        if self.state != State::Stopped || self.finished || self.paused {
            return false;
        }
        if self.ready_frames() != 0 {
            self.state = State::Priming;
        } else if self.eof {
            self.finished = true;
        } else {
            return false;
        }
        true
    }

    /// 0–100 percent of the digital ceiling. Apply on dequeue over 10 ms
    /// from the current gain. Repeating an unchanged target preserves the ramp.
    pub fn set_volume(&mut self, percent: u8) {
        self.gain.set(percent);
    }

    /// Suspend dequeue while keeping the polled FIFO clocked with silence.
    /// Already written FIFO words still play. Resume fades in from zero.
    pub fn set_paused(&mut self, paused: bool) {
        if self.paused != paused && self.state != State::Draining && self.tail == 0 {
            self.paused = paused;
            if paused {
                self.gain.restart();
                if self.release_left == 0 && self.last != [0; 2] {
                    self.release_left = RELEASE_FRAMES;
                }
            }
        }
    }

    /// Discard PCM and halt TX immediately. A failed halt leaves a fault that
    /// must be retried before releasing the FIFO or changing its configuration.
    pub fn abort(&mut self) -> Result<(), F::Error> {
        self.discard();
        if self.state != State::Stopped {
            self.state = State::Fault;
            self.fifo.halt()?;
            self.state = State::Stopped;
        }
        Ok(())
    }

    /// Poll TX once and write at most four complete stereo frames.
    pub fn service(&mut self, budget: usize) -> Result<usize, ServiceError<F::Error>> {
        match self.advance(budget.min(MAX_SERVICE_FRAMES)) {
            Ok(frames) => Ok(frames),
            Err(fault) => {
                self.discard();
                self.state = State::Fault;
                let cleanup_error = self.fifo.halt().err();
                Err(ServiceError {
                    fault,
                    cleanup_error,
                })
            }
        }
    }

    fn discard(&mut self) {
        self.lengths = [0; 2];
        self.read_slot = 0;
        self.offset = 0;
        self.eof = false;
        self.finished = false;
        self.paused = false;
        self.gain.restart();
        self.last = [0; 2];
        self.release_left = 0;
        self.tail = 0;
    }

    fn frame(&mut self) -> Result<Frame, Error<F::Error>> {
        if self.release_left != 0 {
            self.release_left -= 1;
            let frame = self
                .last
                .map(|sample| (i32::from(sample) * self.release_left / RELEASE_FRAMES) as i16);
            if self.release_left == 0 {
                self.last = [0; 2];
            }
            return Ok(frame);
        }
        if self.paused {
            return Ok([0; 2]);
        }
        let length = self.lengths[self.read_slot];
        if length != 0 {
            let frame = self.blocks[self.read_slot][self.offset];
            self.offset += 1;
            if self.offset == length {
                self.lengths[self.read_slot] = 0;
                self.read_slot ^= 1;
                self.offset = 0;
            }
            self.last = self.gain.apply(frame);
            return Ok(self.last);
        }
        if !self.eof {
            return Err(Error::Starved);
        }
        // Begin the silent tail here. A normal EOF can end on any sample.
        if self.last != [0; 2] {
            self.release_left = RELEASE_FRAMES - 1;
            return Ok(self
                .last
                .map(|sample| (i32::from(sample) * self.release_left / RELEASE_FRAMES) as i16));
        }
        if self.tail == 0 {
            self.fifo.request_stop();
        }
        self.tail += 1;
        Ok([0; 2])
    }

    fn advance(&mut self, budget: usize) -> Result<usize, Error<F::Error>> {
        if matches!(self.state, State::Stopped | State::Fault) {
            return Ok(0);
        }
        let priming = self.state == State::Priming;
        let words = super::fifo_words(&mut self.fifo, priming).map_err(Error::Tx)?;
        if self.state == State::Draining {
            if words <= DRAIN_WORDS {
                self.fifo
                    .halt()
                    .map_err(|error| Error::Tx(Fault::Fifo(error)))?;
                self.state = State::Stopped;
                self.finished = true;
            }
            return Ok(0);
        }

        let room = (FIFO_WORDS - words) / 2;
        let mut queued = 0;
        for _ in 0..room.min(budget) {
            let frame = if priming { [0; 2] } else { self.frame()? };
            let slots = frame.map(|sample| (i32::from(sample) << SLOT_SHIFT) as u32);
            self.fifo
                .write_frame(slots)
                .map_err(|error| Error::Tx(Fault::Fifo(error)))?;
            queued += 1;
            if self.tail == TAIL_FRAMES {
                self.state = State::Draining;
                break;
            }
        }
        if priming && queued == room {
            self.fifo
                .start()
                .map_err(|error| Error::Tx(Fault::Fifo(error)))?;
            self.state = State::Running;
        }
        Ok(queued)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use self::std::collections::VecDeque;
    use super::*;
    use crate::stream::Status;

    #[derive(Default)]
    struct Tx {
        words: VecDeque<u32>,
        running: bool,
        fail_halt: bool,
        fail_write: bool,
        stops: usize,
    }

    impl Fifo for Tx {
        type Error = &'static str;

        fn status(&mut self) -> Result<Status, Self::Error> {
            Ok(Status {
                words: self.words.len(),
                underrun: false,
            })
        }

        fn write_frame(&mut self, slots: [u32; 2]) -> Result<(), Self::Error> {
            assert!(self.words.len() <= FIFO_WORDS - 2);
            self.words.push_back(slots[0]);
            if self.fail_write {
                return Err("write");
            }
            self.words.push_back(slots[1]);
            Ok(())
        }

        fn start(&mut self) -> Result<(), Self::Error> {
            assert_eq!(self.words.len(), FIFO_WORDS);
            assert!(!self.running);
            self.running = true;
            Ok(())
        }

        fn request_stop(&mut self) {
            self.stops += 1;
        }

        fn halt(&mut self) -> Result<(), Self::Error> {
            if self.fail_halt {
                return Err("halt");
            }
            self.running = false;
            self.words.clear();
            Ok(())
        }
    }

    fn fill(output: &mut Output<'_, Tx>, samples: &[Frame], last: bool) {
        let mut block = output.write_block().unwrap();
        block.samples()[..samples.len()].copy_from_slice(samples);
        assert!(block.publish(samples.len(), last));
    }

    fn prime(output: &mut Output<'_, Tx>) {
        assert!(output.start());
        for _ in 0..FIFO_WORDS / (2 * MAX_SERVICE_FRAMES) {
            assert_eq!(output.state(), State::Priming);
            assert_eq!(output.service(usize::MAX), Ok(MAX_SERVICE_FRAMES));
        }
        assert_eq!(output.state(), State::Running);
        assert_eq!(output.service(usize::MAX), Ok(0));
    }

    fn step(output: &mut Output<'_, Tx>) -> [u32; 2] {
        output.fifo.words.pop_front().unwrap();
        output.fifo.words.pop_front().unwrap();
        assert_eq!(output.service(1), Ok(1));
        [
            output.fifo.words[FIFO_WORDS - 2],
            output.fifo.words[FIFO_WORDS - 1],
        ]
    }

    fn slots(frame: Frame) -> [u32; 2] {
        frame.map(|sample| (i32::from(sample) << 14) as u32)
    }

    #[test]
    fn loans_publish_prefixes_and_eof_drains_without_playing_stale_data() {
        let mut blocks = [[[12345; 2]; BLOCK_FRAMES]; 2];
        let mut output = Output::new(Tx::default(), &mut blocks);
        assert!(!output.start());
        output.write_block().unwrap().samples()[0] = [6789; 2];
        assert!(
            !output
                .write_block()
                .unwrap()
                .publish(BLOCK_FRAMES + 1, true)
        );
        assert_eq!(output.ready_frames(), 0);
        let first = [[i16::MIN, i16::MAX]; 3];
        let last = [[i16::MAX, i16::MIN]; 2];
        fill(&mut output, &first, false);
        fill(&mut output, &last, true);
        prime(&mut output);
        for (i, frame) in first.into_iter().chain(last).enumerate() {
            let gain = (i32::from(DEFAULT_VOLUME) * 32_768 / 100) * (i as i32 + 1) / 480;
            assert_eq!(
                step(&mut output),
                slots(frame.map(|s| (i32::from(s) * gain / 32_768) as i16))
            );
        }
        let mut count = 0;
        while output.state() == State::Running {
            step(&mut output);
            count += 1;
            assert!(count <= RELEASE_FRAMES as usize + TAIL_FRAMES);
        }
        assert_eq!(count, RELEASE_FRAMES as usize + TAIL_FRAMES);
        assert_eq!(output.state(), State::Draining);
        assert_eq!(output.fifo.stops, 1);
        assert!(!output.finished());
        assert_eq!(output.service(4), Ok(0));
        while output.fifo.words.len() > DRAIN_WORDS {
            assert_eq!(output.fifo.words.pop_front(), Some(0));
        }
        assert_eq!(output.service(0), Ok(0));
        assert!(output.finished());
        assert!(!output.start());
        output.abort().unwrap();
        fill(&mut output, &[], true);
        assert!(output.start());
        assert!(output.finished());
        assert!(!output.fifo.running);
    }

    #[test]
    fn pause_keeps_blocks_and_volume_ramps_at_dequeue_across_reuse() {
        let mut blocks = [[[0; 2]; BLOCK_FRAMES]; 2];
        let mut output = Output::new(Tx::default(), &mut blocks);
        let frame = [i16::MIN, i16::MAX];
        let block = [frame; BLOCK_FRAMES];
        output.set_volume(u8::MAX);
        fill(&mut output, &block, false);
        fill(&mut output, &block, false);
        assert!(output.write_block().is_none());
        prime(&mut output);
        for n in 1..=FADE_FRAMES {
            if output.ready_frames() == BLOCK_FRAMES {
                fill(&mut output, &block, false);
            }
            output.set_volume(100);
            let gain = 32_768 * n as i32 / FADE_FRAMES as i32;
            assert_eq!(
                step(&mut output),
                slots(frame.map(|s| (i32::from(s) * gain / 32_768) as i16))
            );
        }

        output.set_paused(true);
        let ready = output.ready_frames();
        for _ in 0..RELEASE_FRAMES {
            step(&mut output);
        }
        assert_eq!(step(&mut output), [0; 2]);
        assert_eq!(output.ready_frames(), ready);
        assert!(output.write_block().is_none());
        output.set_volume(50);
        output.set_paused(false);
        assert_eq!(step(&mut output), slots([-34, 33]));
        assert_eq!(output.ready_frames(), ready - 1);
        output.abort().unwrap();
        assert_eq!(output.ready_frames(), 0);
        assert!(output.fifo.words.is_empty());
    }

    #[test]
    fn starvation_and_partial_writes_latch_fault_until_confirmed_halt() {
        let mut blocks = [[[0; 2]; BLOCK_FRAMES]; 2];
        let mut output = Output::new(Tx::default(), &mut blocks);
        fill(&mut output, &[[1000; 2]], false);
        prime(&mut output);
        step(&mut output);
        output.fifo.words.pop_front();
        output.fifo.words.pop_front();
        assert_eq!(
            output.service(1),
            Err(ServiceError {
                fault: Error::Starved,
                cleanup_error: None,
            })
        );
        assert_eq!(output.state(), State::Fault);
        assert!(output.write_block().is_none());
        assert!(!output.start());
        output.abort().unwrap();

        fill(&mut output, &[[1000; 2]], false);
        assert!(output.start());
        output.fifo.fail_write = true;
        output.fifo.fail_halt = true;
        assert_eq!(
            output.service(4),
            Err(ServiceError {
                fault: Error::Tx(Fault::Fifo("write")),
                cleanup_error: Some("halt"),
            })
        );
        assert_eq!(output.abort(), Err("halt"));
        assert_eq!(output.state(), State::Fault);
        assert_eq!(output.ready_frames(), 0);
        output.fifo.fail_halt = false;
        assert_eq!(output.abort(), Ok(()));
        assert!(output.fifo.words.is_empty());
        assert_eq!(output.state(), State::Stopped);
    }
}
