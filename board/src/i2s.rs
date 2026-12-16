//! Offline I²S1 TX simulation. See docs/i2s.md for stock evidence and limits.
//! No addresses, register programming, interrupts or timing source.

use crate::audio::{BUFFER_FRAMES, Frame, SlotBuffer, expand};

/// Direct block length in 32-bit source transfers, including silence padding.
pub const BLOCK_WORDS: usize = BUFFER_FRAMES * 2;
const _: () = assert!(echolab::SAMPLE_RATE == 48_000 && BLOCK_WORDS <= 0xff8);

/// One outstanding block. A mock observes the slots synchronously and tracks
/// completion separately. Halt forgets any outstanding work and pending events.
pub trait MockDma {
    type Error;
    fn submit(&mut self, slots: &SlotBuffer, words: usize) -> Result<(), Self::Error>;
    fn complete(&mut self) -> Result<bool, Self::Error>;
    fn halt(&mut self);
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum State {
    Stopped,
    Running,
    Stopping,
    Fault,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Progress {
    Idle,
    Pending,
    Submitted,
    Underflow,
}

/// Reserve separately from the menu stack. Both arrays are fully overwritten
/// before use, so the same storage can serve successive tracks.
#[repr(C)]
pub struct Buffers {
    blocks: [SlotBuffer; 2],
    pcm: [Frame; BUFFER_FRAMES],
}

impl Buffers {
    pub const EMPTY: Self = Self {
        blocks: [[[0; 2]; BUFFER_FRAMES]; 2],
        pcm: [[0; 2]; BUFFER_FRAMES],
    };
}

/// Two blocks total, counting the one in flight.
pub struct Tx<'a, D> {
    dma: D,
    buffers: &'a mut Buffers,
    head: usize,
    occupied: usize,
    in_flight: bool,
    state: State,
}

impl<'a, D: MockDma> Tx<'a, D> {
    pub const fn new(dma: D, buffers: &'a mut Buffers) -> Self {
        Self {
            dma,
            buffers,
            head: 0,
            occupied: 0,
            in_flight: false,
            state: State::Stopped,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Arm only. Prime with refill before the first service call.
    pub fn start(&mut self) -> bool {
        if self.state != State::Stopped {
            return false;
        }
        self.state = State::Running;
        true
    }

    /// Accept one interval. Backpressure never advances the PCM producer.
    pub fn refill(&mut self, produce: impl FnOnce(&mut [Frame]) -> usize) -> bool {
        let Ok(queued) = self.try_refill(|pcm| Ok::<_, core::convert::Infallible>(produce(pcm)));
        queued
    }

    /// A failed read leaves the queue unchanged. The next service call can
    /// drain earlier blocks or submit silence without exposing partial PCM.
    pub fn try_refill<E>(
        &mut self,
        produce: impl FnOnce(&mut [Frame]) -> Result<usize, E>,
    ) -> Result<bool, E> {
        if self.state != State::Running || self.occupied == self.buffers.blocks.len() {
            return Ok(false);
        }
        let pcm = &mut self.buffers.pcm;
        pcm.fill([0; 2]);
        let count = produce(pcm)?.min(BUFFER_FRAMES);
        let tail = (self.head + self.occupied) % self.buffers.blocks.len();
        let (active, padding) = self.buffers.blocks[tail].split_at_mut(count);
        for (slots, &frame) in active.iter_mut().zip(pcm.iter()) {
            *slots = expand(frame);
        }
        padding.fill([0; 2]);
        self.occupied += 1;
        Ok(true)
    }

    /// Suppress rearming. Only the current transfer may finish. Continue
    /// servicing until stopped, or abort if the mock stalls.
    pub fn stop(&mut self) {
        if self.state == State::Running {
            if self.in_flight {
                self.state = State::Stopping;
            } else {
                self.abort();
            }
        }
    }

    /// Immediately discard both buffers. Also acknowledges a latched fault.
    pub fn abort(&mut self) {
        if self.state != State::Stopped {
            self.dma.halt();
            self.occupied = 0;
            self.in_flight = false;
            self.state = State::Stopped;
        }
    }

    /// At most one completion check and one submission. A missed refill
    /// submits fresh zeros. A DMA error halts and requires explicit reset.
    pub fn service(&mut self) -> Result<Progress, D::Error> {
        let result = self.advance();
        if result.is_err() {
            self.abort();
            self.state = State::Fault;
        }
        result
    }

    fn advance(&mut self) -> Result<Progress, D::Error> {
        if matches!(self.state, State::Stopped | State::Fault) {
            return Ok(Progress::Idle);
        }
        if self.in_flight {
            if !self.dma.complete()? {
                return Ok(Progress::Pending);
            }
            self.in_flight = false;
            self.occupied -= 1;
            self.head = (self.head + 1) % self.buffers.blocks.len();
            if self.state == State::Stopping {
                self.abort();
                return Ok(Progress::Idle);
            }
        }
        let progress = if self.occupied == 0 {
            self.buffers.blocks[self.head].fill([0; 2]);
            self.occupied = 1;
            Progress::Underflow
        } else {
            Progress::Submitted
        };
        self.dma
            .submit(&self.buffers.blocks[self.head], BLOCK_WORDS)?;
        self.in_flight = true;
        Ok(progress)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Pipeline;
    use echolab::signal::Signal;

    #[derive(Default)]
    struct Probe {
        active: bool,
        ready: bool,
        fail: bool,
        submissions: usize,
        last: Option<SlotBuffer>,
    }

    impl MockDma for Probe {
        type Error = &'static str;

        fn submit(&mut self, slots: &SlotBuffer, words: usize) -> Result<(), Self::Error> {
            assert!(!self.active);
            assert_eq!(words, 960);
            assert_eq!(size_of_val(slots), words * 4);
            if self.fail {
                return Err("submit");
            }
            self.submissions += 1;
            self.last = Some(*slots);
            self.active = true;
            Ok(())
        }

        fn complete(&mut self) -> Result<bool, Self::Error> {
            assert!(self.active);
            if self.fail {
                return Err("completion");
            }
            self.active = !self.ready;
            Ok(self.ready)
        }

        fn halt(&mut self) {
            self.active = false;
            self.ready = false;
        }
    }

    #[test]
    fn failed_refill_keeps_queued_audio_and_discards_partial_samples() {
        let mut buffers = Buffers::EMPTY;
        let mut tx = Tx::new(Probe::default(), &mut buffers);
        assert!(tx.start());
        assert!(tx.refill(|pcm| {
            pcm[0] = [1, 2];
            1
        }));
        assert_eq!(
            tx.try_refill(|pcm| {
                pcm.fill([123; 2]);
                Err("removed")
            }),
            Err("removed")
        );
        assert_eq!(tx.service(), Ok(Progress::Submitted));
        assert_eq!(tx.dma.last.unwrap()[0], [0x10000, 0x20000]);
        tx.dma.ready = true;
        assert_eq!(tx.service(), Ok(Progress::Underflow));
        assert_eq!(tx.dma.last.unwrap(), [[0; 2]; BUFFER_FRAMES]);
    }

    #[test]
    fn bounded_fifo_stalls_then_zero_fills_and_recovers() {
        let mut buffers = Buffers::EMPTY;
        let mut tx = Tx::new(Probe::default(), &mut buffers);
        assert_eq!(tx.service(), Ok(Progress::Idle));
        assert!(!tx.refill(|_| panic!()));
        assert!(tx.start());
        assert!(!tx.start());
        assert!(tx.refill(|pcm| {
            pcm.fill([1, -2]);
            pcm.len()
        }));
        assert_eq!(tx.service(), Ok(Progress::Submitted));
        assert_eq!(tx.dma.last.unwrap(), [[0x10000, 0xfffe0000]; 480]);
        assert!(tx.refill(|pcm| {
            pcm.fill([-3, 4]);
            1
        }));
        assert_eq!(tx.service(), Ok(Progress::Pending));
        assert!(!tx.refill(|_| panic!()));
        assert_eq!(tx.dma.submissions, 1);
        tx.dma.ready = true;
        assert_eq!(tx.service(), Ok(Progress::Submitted));
        let block = tx.dma.last.unwrap();
        assert_eq!(block[0], expand([-3, 4]));
        assert!(block[1..].iter().all(|&s| s == [0; 2]));
        for _ in 0..2 {
            assert_eq!(tx.service(), Ok(Progress::Underflow));
            assert_eq!(tx.dma.last.unwrap(), [[0; 2]; 480]);
        }
        let mut pipe = Pipeline::new();
        assert!(pipe.start(Signal::Right));
        assert!(tx.refill(|pcm| pipe.fill(pcm)));
        assert_eq!(tx.service(), Ok(Progress::Submitted));
        let block = tx.dma.last.unwrap();
        assert!(block.iter().all(|s| s[0] == 0));
        assert!(block.iter().any(|s| s[1] != 0));
    }

    #[test]
    fn stop_waits_only_for_current_block_and_abort_breaks_stalls() {
        let mut buffers = Buffers::EMPTY;
        let mut tx = Tx::new(Probe::default(), &mut buffers);
        for stalled in [false, true] {
            assert!(tx.start());
            assert_eq!(tx.service(), Ok(Progress::Underflow));
            assert!(tx.refill(|pcm| {
                pcm.fill([1; 2]);
                pcm.len()
            }));
            tx.stop();
            assert_eq!(tx.state(), State::Stopping);
            assert!(!tx.refill(|_| panic!()));
            assert_eq!(tx.service(), Ok(Progress::Pending));
            if stalled {
                tx.abort();
            } else {
                tx.dma.ready = true;
                assert_eq!(tx.service(), Ok(Progress::Idle));
            }
            assert_eq!(tx.state(), State::Stopped);
            assert!(!tx.dma.active);
        }
        assert_eq!(tx.dma.submissions, 2);
        assert!(tx.start());
        tx.stop();
        assert_eq!(tx.service(), Ok(Progress::Idle));
    }

    #[test]
    fn errors_latch_and_flush_work() {
        let mut buffers = Buffers::EMPTY;
        let mut tx = Tx::new(Probe::default(), &mut buffers);
        for error in ["submit", "completion"] {
            assert!(tx.start());
            assert!(tx.refill(|pcm| {
                pcm.fill([-1; 2]);
                pcm.len()
            }));
            if error == "completion" {
                assert_eq!(tx.service(), Ok(Progress::Submitted));
                tx.stop();
            }
            tx.dma.fail = true;
            assert_eq!(tx.service(), Err(error));
            assert_eq!(tx.state(), State::Fault);
            assert!(!tx.dma.active);
            assert!(!tx.start());
            assert_eq!(tx.service(), Ok(Progress::Idle));
            tx.abort();
            tx.dma.fail = false;
        }
        assert!(tx.start());
        assert_eq!(tx.service(), Ok(Progress::Underflow));
        assert_eq!(tx.dma.last.unwrap(), [[0; 2]; 480]);
    }
}
