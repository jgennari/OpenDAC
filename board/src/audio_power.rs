//! Offline playback sequencing. See docs/firmware/audio-power.md for the mock contract.

use crate::{
    audio::{BUFFER_FRAMES, Frame},
    codec::{self, MockBus},
    i2s::{self, Buffers, MockDma, Progress, Tx},
};

pub const BLOCK_US: u64 = BUFFER_FRAMES as u64 * 1_000_000 / echolab::SAMPLE_RATE as u64;

/// Absolute times are monotonic microseconds. Poll and expiry intervals are
/// caller policy, independent of the UI and its idle timers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    poll_us: u64,
    block_timeout_us: u64,
}

impl Timing {
    pub const fn new(poll_us: u64, block_timeout_us: u64) -> Option<Self> {
        if poll_us == 0 || poll_us > BLOCK_US || block_timeout_us < BLOCK_US {
            return None;
        }
        Some(Self {
            poll_us,
            block_timeout_us,
        })
    }
}

/// Scripted confirmations only. These steps have no register implementation.
pub trait MockOutput {
    type Error;

    /// Acknowledge playback after muted format setup and silent DMA priming.
    fn enable(&mut self) -> Result<(), Self::Error>;
    fn mute(&mut self) -> Result<(), Self::Error>;
    /// Acknowledge codec standby and release of stream clocks.
    fn standby(&mut self) -> Result<(), Self::Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Standby,
    Playing,
    Draining(Destination),
    Paused,
    Fault,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    Pause,
    Standby,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error<D, O> {
    Codec(codec::Error),
    Enable(O),
    Mute(O),
    Standby(O),
    Dma(D),
    Underflow,
    Timeout,
    TimeRange,
}

struct Deadlines {
    poll: u64,
    expire: u64,
}

pub struct AudioPower<'a, D, O> {
    tx: Tx<'a, D>,
    output: O,
    timing: Timing,
    state: State,
    deadlines: Option<Deadlines>,
}

impl<'a, D: MockDma, O: MockOutput> AudioPower<'a, D, O> {
    /// The fresh mock starts in standby.
    pub const fn new(dma: D, buffers: &'a mut Buffers, output: O, timing: Timing) -> Self {
        Self {
            tx: Tx::new(dma, buffers),
            output,
            timing,
            state: State::Standby,
            deadlines: None,
        }
    }

    pub const fn state(&self) -> State {
        self.state
    }

    pub fn next_service_us(&self) -> Option<u64> {
        self.deadlines.as_ref().map(|due| due.poll.min(due.expire))
    }

    /// A fresh codec transcript is required for each start from standby.
    /// A command in the wrong state returns false without touching the mocks.
    pub fn start(
        &mut self,
        now_us: u64,
        bus: &mut MockBus<'_>,
    ) -> Result<bool, Error<D::Error, O::Error>> {
        if self.state != State::Standby {
            return Ok(false);
        }
        if let Err(error) = bus.prepare_48k() {
            return self.fail(Error::Codec(error));
        }
        self.prime(now_us)
    }

    /// Resume from the retained muted configuration with fresh silent priming.
    pub fn resume(&mut self, now_us: u64) -> Result<bool, Error<D::Error, O::Error>> {
        if self.state != State::Paused {
            return Ok(false);
        }
        self.prime(now_us)
    }

    fn prime(&mut self, now_us: u64) -> Result<bool, Error<D::Error, O::Error>> {
        self.arm_deadlines(now_us)?;
        self.tx.start();
        self.tx.refill(|_| 0);
        let progress = self.service_tx()?;
        debug_assert_eq!(progress, Progress::Submitted);
        if let Err(error) = self.output.enable() {
            return self.fail(Error::Enable(error));
        }
        self.state = State::Playing;
        Ok(true)
    }

    /// Queued PCM belongs to TX and can be discarded on pause or standby.
    /// Backpressure and inactive states leave the producer untouched.
    pub fn try_refill<E>(
        &mut self,
        produce: impl FnOnce(&mut [Frame]) -> Result<usize, E>,
    ) -> Result<bool, E> {
        if self.state != State::Playing {
            return Ok(false);
        }
        let result = self.tx.try_refill(produce);
        if result.is_err() {
            self.isolate();
        }
        result
    }

    pub fn pause(&mut self) -> Result<bool, Error<D::Error, O::Error>> {
        if self.state != State::Playing {
            return Ok(false);
        }
        self.begin_drain(Destination::Pause)?;
        Ok(true)
    }

    pub fn standby(&mut self) -> Result<bool, Error<D::Error, O::Error>> {
        match self.state {
            State::Playing => self.begin_drain(Destination::Standby)?,
            State::Draining(Destination::Pause) => {
                self.state = State::Draining(Destination::Standby);
            }
            State::Paused => self.finish(Destination::Standby)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn begin_drain(&mut self, destination: Destination) -> Result<(), Error<D::Error, O::Error>> {
        if let Err(error) = self.output.mute() {
            return self.fail(Error::Mute(error));
        }
        self.tx.stop();
        self.state = State::Draining(destination);
        Ok(())
    }

    fn finish(&mut self, destination: Destination) -> Result<(), Error<D::Error, O::Error>> {
        self.deadlines = None;
        self.state = match destination {
            Destination::Pause => State::Paused,
            Destination::Standby => {
                if let Err(error) = self.output.standby() {
                    return self.fail(Error::Standby(error));
                }
                State::Standby
            }
        };
        Ok(())
    }

    /// At most one poll after the service deadline. Completion at the expiry
    /// timestamp is accepted. A late call faults before polling or rearming.
    pub fn service(&mut self, now_us: u64) -> Result<(), Error<D::Error, O::Error>> {
        let Some(due) = &self.deadlines else {
            return Ok(());
        };
        let expire = due.expire;
        if now_us < due.poll.min(expire) {
            return Ok(());
        }
        if now_us > expire {
            return self.fail(Error::Timeout);
        }

        match self.service_tx()? {
            Progress::Idle => {
                if let State::Draining(destination) = self.state {
                    self.finish(destination)?;
                }
            }
            Progress::Pending if now_us == expire => return self.fail(Error::Timeout),
            Progress::Pending => {
                self.deadlines = Some(Deadlines {
                    poll: now_us.saturating_add(self.timing.poll_us),
                    expire,
                });
            }
            Progress::Submitted => self.arm_deadlines(now_us)?,
            Progress::Underflow => return self.fail(Error::Underflow),
        }
        Ok(())
    }

    fn arm_deadlines(&mut self, now_us: u64) -> Result<(), Error<D::Error, O::Error>> {
        let Some(expire) = now_us.checked_add(self.timing.block_timeout_us) else {
            return self.fail(Error::TimeRange);
        };
        self.deadlines = Some(Deadlines {
            poll: now_us + self.timing.poll_us,
            expire,
        });
        Ok(())
    }

    fn service_tx(&mut self) -> Result<Progress, Error<D::Error, O::Error>> {
        match self.tx.service() {
            Ok(progress) => Ok(progress),
            Err(error) => self.fail(Error::Dma(error)),
        }
    }

    fn fail<T>(
        &mut self,
        error: Error<D::Error, O::Error>,
    ) -> Result<T, Error<D::Error, O::Error>> {
        self.isolate();
        Err(error)
    }

    fn isolate(&mut self) {
        self.state = State::Fault;
        self.deadlines = None;
        let _ = self.output.mute();
        if self.tx.state() != i2s::State::Fault {
            self.tx.abort();
        }
        let _ = self.output.standby();
    }
}

#[cfg(test)]
mod tests {
    use core::cell::{Cell, RefCell};

    use super::*;
    use crate::{audio::SlotBuffer, i2s::BLOCK_WORDS};

    use crate::codec::MOCK_REPLIES_48K as REPLIES;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Op {
        Silence,
        Pcm,
        Poll,
        Halt,
        Enable,
        Mute,
        Standby,
    }

    struct Script {
        log: RefCell<([Op; 32], usize)>,
        ready: Cell<bool>,
        fail: Option<Op>,
    }

    impl Script {
        fn new(fail: Option<Op>) -> Self {
            Self {
                log: RefCell::new(([Op::Halt; 32], 0)),
                ready: Cell::new(false),
                fail,
            }
        }

        fn record(&self, op: Op) -> Result<(), Op> {
            let (ops, len) = &mut *self.log.borrow_mut();
            ops[*len] = op;
            *len += 1;
            if self.fail == Some(op) {
                return Err(op);
            }
            Ok(())
        }

        fn expect(&self, expected: &[Op]) {
            let (ops, len) = &*self.log.borrow();
            assert_eq!(&ops[..*len], expected);
        }

        fn player<'a>(&'a self, buffers: &'a mut Buffers) -> AudioPower<'a, &'a Self, &'a Self> {
            AudioPower::new(self, buffers, self, Timing::new(4_000, 11_000).unwrap())
        }
    }

    impl MockDma for &Script {
        type Error = Op;

        fn submit(&mut self, slots: &SlotBuffer, words: usize) -> Result<(), Op> {
            assert_eq!(words, BLOCK_WORDS);
            let op = if slots.iter().all(|&frame| frame == [0; 2]) {
                Op::Silence
            } else {
                assert_eq!(slots[0], [0xffff_0000, 0x0002_0000]);
                assert!(slots[1..].iter().all(|&frame| frame == [0; 2]));
                Op::Pcm
            };
            self.record(op)
        }

        fn complete(&mut self) -> Result<bool, Op> {
            self.record(Op::Poll)?;
            Ok(self.ready.replace(false))
        }

        fn halt(&mut self) {
            self.ready.set(false);
            self.record(Op::Halt).unwrap();
        }
    }

    impl MockOutput for &Script {
        type Error = Op;

        fn enable(&mut self) -> Result<(), Op> {
            self.record(Op::Enable)
        }

        fn mute(&mut self) -> Result<(), Op> {
            self.record(Op::Mute)
        }

        fn standby(&mut self) -> Result<(), Op> {
            self.record(Op::Standby)
        }
    }

    fn pcm(frames: &mut [Frame]) -> Result<usize, Op> {
        frames[0] = [-1, 2];
        Ok(1)
    }

    #[test]
    fn muted_prime_pause_resume_and_standby() {
        use Op::*;
        let mut buffers = Buffers::EMPTY;
        let script = Script::new(None);
        let mut audio = script.player(&mut buffers);
        let mut bus = MockBus::new(&REPLIES, None);
        assert_eq!(audio.next_service_us(), None);
        assert_eq!(audio.start(100, &mut bus), Ok(true));
        assert_eq!(audio.start(100, &mut bus), Ok(false));
        assert_eq!(bus.trace().len(), 73);
        assert_eq!(audio.next_service_us(), Some(4_100));
        assert_eq!(audio.try_refill(pcm), Ok(true));
        assert_eq!(
            audio.try_refill(|_| -> Result<usize, Op> { panic!() }),
            Ok(false)
        );
        audio.service(4_099).unwrap();
        script.expect(&[Silence, Enable]);

        script.ready.set(true);
        audio.service(10_100).unwrap();
        assert_eq!(audio.try_refill(pcm), Ok(true));
        assert_eq!(audio.pause(), Ok(true));
        assert_eq!(audio.state(), State::Draining(Destination::Pause));
        assert_eq!(
            audio.try_refill(|_| -> Result<usize, Op> { panic!() }),
            Ok(false)
        );
        assert_eq!(audio.resume(10_100), Ok(false));
        script.ready.set(true);
        audio.service(20_100).unwrap();
        assert_eq!(audio.state(), State::Paused);
        assert_eq!(audio.next_service_us(), None);

        assert_eq!(audio.resume(30_000), Ok(true));
        assert_eq!(audio.pause(), Ok(true));
        assert_eq!(audio.standby(), Ok(true));
        script.ready.set(true);
        audio.service(41_000).unwrap();
        assert_eq!(audio.state(), State::Standby);
        assert_eq!(audio.next_service_us(), None);
        script.expect(&[
            Silence, Enable, Poll, Pcm, Mute, Poll, Halt, Silence, Enable, Mute, Poll, Halt,
            Standby,
        ]);
    }

    #[test]
    fn drain_has_fixed_expiry_and_fault_is_terminal() {
        use Op::*;
        let mut buffers = Buffers::EMPTY;
        let script = Script::new(None);
        let mut audio = script.player(&mut buffers);
        let mut bus = MockBus::new(&REPLIES, None);
        audio.start(0, &mut bus).unwrap();
        audio.pause().unwrap();
        audio.service(4_000).unwrap();
        audio.service(8_000).unwrap();
        assert_eq!(audio.next_service_us(), Some(11_000));
        assert_eq!(audio.standby(), Ok(true));
        assert_eq!(audio.service(11_000), Err(Error::Timeout));
        assert_eq!(audio.state(), State::Fault);
        assert_eq!(audio.next_service_us(), None);
        assert_eq!(audio.start(12_000, &mut bus), Ok(false));
        assert_eq!(audio.resume(12_000), Ok(false));
        assert_eq!(audio.service(12_000), Ok(()));
        script.expect(&[Silence, Enable, Mute, Poll, Poll, Poll, Mute, Halt, Standby]);
    }

    #[test]
    fn late_service_and_underrun_fail_closed() {
        use Op::*;
        for (now_us, error, log) in [
            (
                11_001,
                Error::Timeout,
                &[Silence, Enable, Mute, Halt, Standby][..],
            ),
            (
                10_000,
                Error::Underflow,
                &[Silence, Enable, Poll, Silence, Mute, Halt, Standby][..],
            ),
        ] {
            let mut buffers = Buffers::EMPTY;
            let script = Script::new(None);
            let mut audio = script.player(&mut buffers);
            audio.start(0, &mut MockBus::new(&REPLIES, None)).unwrap();
            script.ready.set(true);
            assert_eq!(audio.service(now_us), Err(error));
            assert_eq!(audio.state(), State::Fault);
            script.expect(log);
        }
    }

    #[test]
    fn codec_and_dma_failures_stop_progress() {
        use Op::*;
        let mut buffers = Buffers::EMPTY;
        let script = Script::new(None);
        let mut audio = script.player(&mut buffers);
        assert_eq!(
            audio.start(0, &mut MockBus::new(&REPLIES, Some(72))),
            Err(Error::Codec(codec::Error::Bus { index: 72 }))
        );
        assert_eq!(audio.state(), State::Fault);
        script.expect(&[Mute, Standby]);

        let script = Script::new(Some(Silence));
        let mut audio = script.player(&mut buffers);
        assert_eq!(
            audio.start(0, &mut MockBus::new(&REPLIES, None)),
            Err(Error::Dma(Silence))
        );
        assert_eq!(audio.state(), State::Fault);
        script.expect(&[Silence, Halt, Mute, Standby]);

        let script = Script::new(Some(Poll));
        let mut audio = script.player(&mut buffers);
        audio.start(0, &mut MockBus::new(&REPLIES, None)).unwrap();
        assert_eq!(audio.service(4_000), Err(Error::Dma(Poll)));
        assert_eq!(audio.state(), State::Fault);
        script.expect(&[Silence, Enable, Poll, Halt, Mute, Standby]);
    }

    #[test]
    fn output_errors_never_confirm_play_pause_or_standby() {
        use Op::*;
        for fail in [Enable, Mute, Standby] {
            let mut buffers = Buffers::EMPTY;
            let script = Script::new(Some(fail));
            let mut audio = script.player(&mut buffers);
            let start = audio.start(0, &mut MockBus::new(&REPLIES, None));
            match fail {
                Enable => assert_eq!(start, Err(Error::Enable(Enable))),
                Mute => {
                    assert_eq!(start, Ok(true));
                    assert_eq!(audio.pause(), Err(Error::Mute(Mute)));
                }
                Standby => {
                    assert_eq!(start, Ok(true));
                    assert_eq!(audio.standby(), Ok(true));
                    script.ready.set(true);
                    assert_eq!(audio.service(10_000), Err(Error::Standby(Standby)));
                }
                _ => unreachable!(),
            }
            assert_eq!(audio.state(), State::Fault);
            assert_eq!(audio.next_service_us(), None);
        }
    }

    #[test]
    fn producer_and_clock_errors_latch_fault() {
        let mut buffers = Buffers::EMPTY;
        let script = Script::new(None);
        let mut audio = script.player(&mut buffers);
        audio.start(0, &mut MockBus::new(&REPLIES, None)).unwrap();
        assert_eq!(audio.try_refill(|_| Err("read")), Err("read"));
        assert_eq!(audio.state(), State::Fault);
        assert_eq!(audio.next_service_us(), None);

        let mut audio = script.player(&mut buffers);
        assert_eq!(
            audio.start(u64::MAX, &mut MockBus::new(&REPLIES, None)),
            Err(Error::TimeRange)
        );
        assert_eq!(audio.state(), State::Fault);
        assert_eq!(Timing::new(0, BLOCK_US), None);
        assert_eq!(Timing::new(BLOCK_US + 1, BLOCK_US), None);
        assert_eq!(Timing::new(1, BLOCK_US - 1), None);
    }
}
