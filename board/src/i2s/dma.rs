//! Foreground-polled direct transfers from SYSRAM0 to I²S1 TX on RKNanoD.
//! See docs/firmware/audio-dma.md for integration and qualification.

use crate::audio::{BUFFER_FRAMES, Frame, SlotBuffer, expand};
use crate::panel_bus::Registers;

pub mod chain;
mod controller;
#[cfg(feature = "audio-engine-output-irq")]
pub use controller::fault_halt;
use controller::{Controller, Halt};

pub const BLOCK_FRAMES: usize = BUFFER_FRAMES;
pub type Block = SlotBuffer;
pub type Buffers = [Block; 2];

/// Convert signed right-aligned 24-bit stereo PCM to left-aligned 32-bit slots.
pub fn expand_24(frame: [i32; 2]) -> [u32; 2] {
    frame.map(|sample| (sample.clamp(-0x80_0000, 0x7f_ffff) as u32) << 8)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rate {
    Hz44100,
    Hz48000,
    Hz88200,
    Hz96000,
}

impl Rate {
    pub const fn hz(self) -> u32 {
        match self {
            Self::Hz44100 => 44_100,
            Self::Hz48000 => 48_000,
            Self::Hz88200 => 88_200,
            Self::Hz96000 => 96_000,
        }
    }

    fn block_us(self) -> u32 {
        (BLOCK_FRAMES as u32 * 1_000_000).div_ceil(self.hz())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Stopped,
    Running,
    Finishing,
    Draining,
    Aborting,
    Fault,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Memory,
    Configuration,
    Busy,
    Dma,
    Underrun,
    FifoLevel,
    Start,
    Deadline,
    Halt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    Idle,
    Pending,
    Submitted,
    Underflow,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counters {
    /// Source frames in completed DMA blocks. I²S may still have queued words.
    pub frames: u64,
    /// Silent blocks inserted when no source block was ready at rearm.
    pub underflows: u32,
}

struct Flight {
    index: usize,
    frames: usize,
    guard: bool,
    silent: bool,
}

/// Two static source blocks and one foreground-owned DMAC1 channel.
pub struct Playback<'a, R: Registers, C: FnMut() -> u32> {
    controller: Controller<'a, R>,
    blocks: [&'static mut Block; 2],
    addresses: [u32; 2],
    ready: [usize; 2],
    ready_silent: [bool; 2],
    next: usize,
    active: Option<Flight>,
    now_us: C,
    since: u32,
    rate: Rate,
    tx_started: bool,
    fault_latched: bool,
    natural_drain: bool,
    state: State,
    counters: Counters,
}

impl<'a, R: Registers, C: FnMut() -> u32> Playback<'a, R, C> {
    /// Attach to clocked, configured, idle hardware. This only reads registers.
    ///
    /// # Safety
    ///
    /// The caller must own DMAC1, I²S1 and request 2 exclusively across both cores,
    /// keep their clocks and resets stable, and exclude IRQ handlers and other
    /// users. Use ordered volatile MMIO and an advancing wraparound µs clock.
    /// Both blocks must be private, DMA-visible, identity-mapped, and coherent
    /// with Cortex-M3 writes. Their addresses must be reserved for the lifetime
    /// of the firmware, including after a failed abort or drop. Before handing
    /// the hardware to another user, confirm abort succeeded or recover via a
    /// separately qualified reset. The caller owns codec mute, pads and clocks.
    /// Keep output isolated before and throughout `abort`, including after a
    /// timeout, since it can start the serializer to drain an interrupted prefill.
    #[allow(unsafe_code)]
    pub unsafe fn attach(
        io: &'a mut R,
        now_us: C,
        rate: Rate,
        buffers: &'static mut Buffers,
    ) -> Result<Self, Error> {
        let [first, second] = buffers;
        let addresses = [
            u32::try_from(core::ptr::from_ref(&*first).addr()).map_err(|_| Error::Memory)?,
            u32::try_from(core::ptr::from_ref(&*second).addr()).map_err(|_| Error::Memory)?,
        ];
        Self::attach_at(io, now_us, rate, [first, second], addresses)
    }

    /// Attach a host register model using simulated SYSRAM0 addresses.
    #[cfg(not(target_os = "none"))]
    pub fn attach_model(
        io: &'a mut R,
        now_us: C,
        rate: Rate,
        buffers: &'static mut Buffers,
        addresses: [u32; 2],
    ) -> Result<Self, Error> {
        let [first, second] = buffers;
        Self::attach_at(io, now_us, rate, [first, second], addresses)
    }

    fn attach_at(
        io: &'a mut R,
        now_us: C,
        rate: Rate,
        blocks: [&'static mut Block; 2],
        addresses: [u32; 2],
    ) -> Result<Self, Error> {
        const BYTES: u32 = size_of::<Block>() as u32;
        let ram = crate::memory::SYSRAM0;
        if addresses.iter().any(|&addr| {
            addr % align_of::<Block>() as u32 != 0 || !(ram.start..=ram.end - BYTES).contains(&addr)
        }) || addresses[0].abs_diff(addresses[1]) < BYTES
        {
            return Err(Error::Memory);
        }
        let controller = Controller::attach(io)?;
        Ok(Self {
            controller,
            blocks,
            addresses,
            ready: [0; 2],
            ready_silent: [false; 2],
            next: 0,
            active: None,
            now_us,
            since: 0,
            rate,
            tx_started: false,
            fault_latched: false,
            natural_drain: false,
            state: State::Stopped,
            counters: Counters::default(),
        })
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// The configured playback rate used for DMA deadlines.
    pub const fn rate(&self) -> Rate {
        self.rate
    }

    /// Age of the active DMA block in the playback clock domain.
    pub fn block_age_us(&self, now: u32) -> u32 {
        now.wrapping_sub(self.since)
    }

    pub fn counters(&self) -> Counters {
        self.counters
    }

    /// Last pending or failed hardware retirement gate. See controller::HaltDetail
    /// for the diagnostic codes. Zero means no gate has been reported.
    pub fn halt_detail(&self) -> u32 {
        self.controller.halt_detail()
    }

    /// Arm the queue. Fill at least one block before the first service call.
    pub fn start(&mut self) -> bool {
        if self.state != State::Stopped {
            return false;
        }
        self.counters = Counters::default();
        self.state = State::Running;
        true
    }

    /// Queue up to one block. Returns the accepted frame count.
    pub fn enqueue_pcm16(&mut self, pcm: &[Frame]) -> usize {
        self.refill_slots(|block| {
            let count = pcm.len().min(BLOCK_FRAMES);
            for (slot, frame) in block.iter_mut().zip(&pcm[..count]) {
                *slot = expand(*frame);
            }
            count
        })
    }

    /// Queue signed right-aligned 24-bit stereo PCM.
    pub fn enqueue_pcm24(&mut self, pcm: &[[i32; 2]]) -> usize {
        self.refill_slots(|block| {
            let count = pcm.len().min(BLOCK_FRAMES);
            for (slot, frame) in block.iter_mut().zip(&pcm[..count]) {
                *slot = expand_24(*frame);
            }
            count
        })
    }

    /// Queue one full block of silence, with the same frame accounting as PCM.
    pub fn enqueue_silence(&mut self) -> usize {
        self.refill(
            |block| {
                block.fill([0; 2]);
                BLOCK_FRAMES
            },
            true,
        )
    }

    /// Fill a free block with left-aligned slot words in left/right order.
    /// Returning zero leaves the block free. A short block is zero padded.
    /// The producer is called only when a block is CPU-owned and available.
    pub fn refill_slots(&mut self, fill: impl FnOnce(&mut Block) -> usize) -> usize {
        self.refill(fill, false)
    }

    fn refill(&mut self, fill: impl FnOnce(&mut Block) -> usize, silent: bool) -> usize {
        if self.state != State::Running {
            return 0;
        }
        let index = if self.ready[self.next] == 0 {
            self.next
        } else {
            self.next ^ 1
        };
        if self.ready[index] != 0 || self.active.as_ref().is_some_and(|a| a.index == index) {
            return 0;
        }
        let block = &mut *self.blocks[index];
        let frames = fill(block).min(BLOCK_FRAMES);
        block[frames..].fill([0; 2]);
        self.ready[index] = frames;
        self.ready_silent[index] = silent;
        frames
    }

    /// EOF. Drain queued audio and a silent block, then stop and clear TX.
    pub fn finish(&mut self) {
        if self.state == State::Running {
            self.state = State::Finishing;
        }
    }

    /// Stop rearming and discard queued audio. A known-silent block already
    /// clocking out can complete naturally before falling back to suspend.
    /// Isolate output before calling. If Stop interrupts prefill, this can start
    /// TX while the suspended DMA channel drains its FIFO. Keep output isolated
    /// until this returns `Ok(true)` or separately qualified recovery completes.
    /// Retry on `Ok(false)`. On error the source remains reserved, and the
    /// caller may retry after ensuring clocks and the timebase are still live.
    /// This also acknowledges a fault once hardware cleanup has succeeded.
    pub fn abort(&mut self) -> Result<bool, Error> {
        if self.state == State::Stopped {
            return Ok(true);
        }
        let now = (self.now_us)();
        if self.state != State::Aborting {
            self.fault_latched = false;
            self.state = State::Aborting;
            self.since = now;
            self.natural_drain = self.active.as_ref().is_some_and(|flight| flight.silent);
        }
        if self.natural_drain {
            if now.wrapping_sub(self.since) < self.rate.block_us() + CLEANUP_US
                && self.controller.wait_for_natural_drain()
            {
                return Ok(false);
            }
            self.natural_drain = false;
            self.since = now;
        }
        if self.cleanup(Halt::MutedDrain) {
            self.reset_queue();
            self.state = State::Stopped;
            return Ok(true);
        }
        if (self.now_us)().wrapping_sub(self.since) < CLEANUP_US {
            return Ok(false);
        }
        self.state = State::Fault;
        Err(Error::Halt)
    }

    /// Poll frequently enough to rearm within the residual I²S FIFO budget.
    /// This performs at most one completion and one submission per call.
    pub fn service(&mut self) -> Result<Progress, Error> {
        self.poll(false)
    }

    /// Native tracks keep TX running on fault so the codec can mute before
    /// shutdown. Use this throughout the track and close with explicit abort
    /// after codec isolation, including at EOF (without calling finish).
    pub fn service_latched(&mut self) -> Result<Progress, Error> {
        self.poll(true)
    }

    fn poll(&mut self, latch: bool) -> Result<Progress, Error> {
        if matches!(self.state, State::Stopped | State::Fault | State::Aborting) {
            return Ok(Progress::Idle);
        }
        let now = (self.now_us)();
        let result = self.advance(now);
        if result.is_err() {
            self.state = State::Fault;
            self.fault_latched = latch;
            if !latch {
                let _ = self.cleanup(Halt::Passive);
            }
        }
        result
    }

    /// Poll a latched fault without stopping or starting TX. Once DMA is
    /// isolated from the FIFO, feed it zero words directly. A true return
    /// reports a refill with XFER still running and underrun status clear.
    /// This needs foreground service within the residual FIFO time budget.
    pub fn service_fault_silence(&mut self) -> bool {
        self.fault_latched && self.controller.feed_fault_zeros()
    }

    fn advance(&mut self, now: u32) -> Result<Progress, Error> {
        if self.state == State::Draining {
            if self.controller.words()? == 0 && self.cleanup(Halt::Passive) {
                self.reset_queue();
                self.state = State::Stopped;
                return Ok(Progress::Idle);
            }
            return self.pending(now, CLEANUP_US);
        }

        if self.active.is_some() {
            if !self.tx_started {
                self.controller.check_dma()?;
                if self.controller.words()? < 8 {
                    return self.pending(now, CLEANUP_US);
                }
                self.controller.start_tx()?;
                self.tx_started = true;
                self.since = now;
            }
            let completed = self.controller.complete()?;
            let guard_finished = completed && self.active.as_ref().is_some_and(|a| a.guard);
            if !guard_finished && self.controller.underrun() {
                return Err(Error::Underrun);
            }
            if !completed {
                return self.pending(now, self.rate.block_us() + CLEANUP_US);
            }
            let flight = self.active.take().expect("checked active block");
            self.counters.frames += flight.frames as u64;
            if guard_finished {
                self.since = now;
                self.state = State::Draining;
                return Ok(Progress::Pending);
            }
        }

        let index = self.next;
        let frames = core::mem::take(&mut self.ready[index]);
        let silent = core::mem::take(&mut self.ready_silent[index]) || frames == 0;
        let guard = frames == 0 && self.state == State::Finishing;
        if frames == 0 {
            if !self.tx_started {
                if guard {
                    self.state = State::Stopped;
                    return Ok(Progress::Idle);
                }
                return Ok(Progress::Pending);
            }
            self.blocks[index].fill([0; 2]);
        }

        self.active = Some(Flight {
            index,
            frames,
            guard,
            silent,
        });
        self.controller.submit(self.addresses[index])?;
        self.since = now;
        self.next ^= 1;
        if frames == 0 && !guard {
            self.counters.underflows = self.counters.underflows.saturating_add(1);
            Ok(Progress::Underflow)
        } else {
            Ok(Progress::Submitted)
        }
    }

    fn pending(&self, now: u32, limit: u32) -> Result<Progress, Error> {
        if now.wrapping_sub(self.since) >= limit {
            Err(Error::Deadline)
        } else {
            Ok(Progress::Pending)
        }
    }

    fn cleanup(&mut self, halt: Halt) -> bool {
        if !self.controller.halt(halt) {
            return false;
        }
        self.active = None;
        true
    }

    fn reset_queue(&mut self) {
        self.ready = [0; 2];
        self.ready_silent = [false; 2];
        self.next = 0;
        self.tx_started = false;
    }
}

impl<R: Registers, C: FnMut() -> u32> Drop for Playback<'_, R, C> {
    fn drop(&mut self) {
        // The static borrow cannot escape even if hardware has not released it.
        if !self.fault_latched {
            let _ = self.cleanup(Halt::Passive);
        }
    }
}

const CLEANUP_US: u32 = 2_000;

#[cfg(test)]
mod tests;
