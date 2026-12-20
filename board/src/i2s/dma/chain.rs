//! Opt-in, finite linked-list TX for isolated RKNanoD diagnostics.
//! See docs/dma-chain.md for the retirement contract and qualification gates.

use super::{
    BLOCK_FRAMES, Block, CLEANUP_US, Error, Rate, State,
    controller::{CONTROL, Controller, Halt, LINK, TXDR},
};
use crate::panel_bus::Registers;
use core::ptr::addr_of_mut;

#[cfg(feature = "audio-engine-irq")]
pub mod rolling;

const MAX_ENTRIES: usize = 18;
const PREFILL_WORDS: usize = 8;

#[repr(C)]
struct Descriptor {
    source: u32,
    destination: u32,
    next: u32,
    control: u32,
    count: u32,
    status: u32,
}

impl Descriptor {
    const ZERO: Self = Self {
        source: 0,
        destination: 0,
        next: 0,
        control: 0,
        count: 0,
        status: 0,
    };
}

const _: () = assert!(size_of::<Descriptor>() == 24);

/// Permanent, exclusive SYSRAM0 arena. N includes the silent terminator.
/// The hardware may update descriptor count/status while the list is active.
#[repr(C)]
pub struct Storage<const N: usize> {
    blocks: [Block; N],
    descriptors: [Descriptor; N],
}

impl<const N: usize> Storage<N> {
    pub const fn new() -> Self {
        Self {
            blocks: [[[0; 2]; BLOCK_FRAMES]; N],
            descriptors: [Descriptor::ZERO; N],
        }
    }
}

impl<const N: usize> Default for Storage<N> {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Pending,
    /// The whole finite batch retired and TX cleanup finished. Counts source
    /// frames only, excluding the silent terminator.
    Complete {
        frames: u32,
    },
}

/// One Core A owner. Dropping an active or quarantined chain leaves hardware
/// untouched and does not return the static storage.
pub struct Chain<'a, R, C, const N: usize> {
    controller: Controller<'a, R>,
    storage: *mut Storage<N>,
    address: u32,
    now_us: C,
    rate: Rate,
    state: State,
    first_fault: Option<Error>,
    quarantined: bool,
    entries: usize,
    frames: u32,
    since: u32,
    empty_since: Option<u32>,
}

impl<'a, R: Registers, C: FnMut() -> u32, const N: usize> Chain<'a, R, C, N> {
    /// Attach to a configured, idle controller. This only reads MMIO.
    ///
    /// # Safety
    ///
    /// Core A must own all of DMAC1 and I²S1 exclusively across both cores.
    /// Keep output isolated, clocks and resets stable, and IRQ handlers
    /// excluded. Use ordered volatile MMIO and an advancing wraparound µs
    /// clock. The caller verifies rate and reserves the entire unique storage
    /// in coherent, identity-mapped SYSRAM0, disjoint from loader, firmware,
    /// stacks, other cores and DMA users. Reserve it even after drop. After
    /// quarantine or active drop, no successor may use DMA, I²S, storage or
    /// change required clocks until separately qualified recovery.
    #[allow(unsafe_code)]
    pub unsafe fn attach(
        io: &'a mut R,
        now_us: C,
        rate: Rate,
        storage: &'static mut Storage<N>,
    ) -> Result<Self, Error> {
        let address =
            u32::try_from(core::ptr::from_mut(storage).addr()).map_err(|_| Error::Memory)?;
        Self::attach_at(io, now_us, rate, storage, address)
    }

    /// Attach a host register model using a simulated SYSRAM0 base.
    #[cfg(not(target_os = "none"))]
    pub fn attach_model(
        io: &'a mut R,
        now_us: C,
        rate: Rate,
        storage: &'static mut Storage<N>,
        address: u32,
    ) -> Result<Self, Error> {
        Self::attach_at(io, now_us, rate, storage, address)
    }

    fn attach_at(
        io: &'a mut R,
        now_us: C,
        rate: Rate,
        storage: &'static mut Storage<N>,
        address: u32,
    ) -> Result<Self, Error> {
        if !(2..=MAX_ENTRIES).contains(&N) {
            return Err(Error::Memory);
        }
        let ram = crate::memory::SYSRAM0;
        let end = address
            .checked_add(size_of::<Storage<N>>() as u32)
            .ok_or(Error::Memory)?;
        if !address.is_multiple_of(align_of::<Storage<N>>() as u32)
            || address < ram.start
            || end > ram.end
        {
            return Err(Error::Memory);
        }
        Ok(Self {
            controller: Controller::attach(io)?,
            storage: core::ptr::from_mut(storage),
            address,
            now_us,
            rate,
            state: State::Stopped,
            first_fault: None,
            quarantined: false,
            entries: 0,
            frames: 0,
            since: 0,
            empty_since: None,
        })
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn fault(&self) -> Option<Error> {
        self.first_fault
    }

    pub fn halt_detail(&self) -> u32 {
        self.controller.halt_detail()
    }

    /// Stage one source block. Zero leaves the entry free. Returning more than
    /// BLOCK_FRAMES is an error and leaves the entry free.
    pub fn refill_slots(&mut self, fill: impl FnOnce(&mut Block) -> usize) -> Result<usize, Error> {
        self.check_preparing()?;
        if self.entries == N - 1 {
            return Err(Error::Busy);
        }
        let index = self.entries;
        let block = self.block(index);
        block.fill([0; 2]);
        let frames = fill(block);
        if frames > BLOCK_FRAMES {
            return Err(Error::Configuration);
        }
        if frames != 0 {
            self.describe(index, frames, self.descriptor_address(index + 1));
            self.entries += 1;
            self.frames += frames as u32;
        }
        Ok(frames)
    }

    /// Seal with one full silent block and arm the channel exactly once.
    /// Poll promptly for prefill and TX start.
    pub fn submit(&mut self) -> Result<(), Error> {
        self.seal()?;
        self.arm()
    }

    /// Seal two immutable banks in the diagnostic's four-slot arena.
    /// Slot 1 is the first bank's terminal source block. Slot 3 is
    /// the second bank's silent terminator and the seed for both arms.
    #[cfg(feature = "live-dma-trial")]
    pub fn submit_bench(&mut self, first_tail_frames: usize) -> Result<(), Error> {
        if N != 4 || self.entries != 3 || !(1..=BLOCK_FRAMES).contains(&first_tail_frames) {
            return Err(Error::Configuration);
        }
        self.seal()?;
        self.describe(1, first_tail_frames, 0);
        self.arm()?;
        self.controller.set_chain_terminal(
            self.address + size_of::<Block>() as u32,
            (first_tail_frames * 2) as u32,
        );
        Ok(())
    }

    /// Acknowledge the first bank and rearm the prebuilt successor while
    /// the serializer runs. Call only from the exclusive terminal IRQ.
    #[cfg(feature = "live-dma-trial")]
    pub fn rollover_bench(&mut self) -> Result<bool, Error> {
        if self.state != State::Finishing || N != 4 {
            return Err(Error::Busy);
        }
        if self.controller.underrun() {
            return Err(Error::Underrun);
        }
        if !self.controller.complete_chain()? {
            return Ok(false);
        }
        let silence = self.address + (3 * size_of::<Block>()) as u32;
        self.controller
            .rearm_bench(self.descriptor_address(2), silence)?;
        self.since = (self.now_us)();
        Ok(true)
    }

    /// Copy the prepared descriptor and payload to a host bus model
    /// before executing the same register submit sequence as the target.
    #[cfg(not(target_os = "none"))]
    #[allow(unsafe_code)]
    pub fn submit_model(
        &mut self,
        mut publish: impl FnMut(u32, [u32; 6], &[[u32; 2]]),
    ) -> Result<(), Error> {
        self.seal()?;
        for index in 0..=self.entries {
            // SAFETY: no descriptor is reachable until arm, and the callback
            // borrows the payload only for this invocation.
            let descriptor = unsafe { &(*self.storage).descriptors[index] };
            let words = [
                descriptor.source,
                descriptor.destination,
                descriptor.next,
                descriptor.control,
                descriptor.count,
                descriptor.status,
            ];
            let address = self.descriptor_address(index);
            publish(
                address,
                words,
                &self.block(index)[..(words[4] / 2) as usize],
            );
        }
        self.arm()
    }

    fn seal(&mut self) -> Result<(), Error> {
        self.check_preparing()?;
        if self.entries == 0 {
            return Err(Error::Configuration);
        }
        self.block(self.entries).fill([0; 2]);
        self.describe(self.entries, BLOCK_FRAMES, 0);
        Ok(())
    }

    fn arm(&mut self) -> Result<(), Error> {
        self.since = (self.now_us)();
        let silence = self.address + (self.entries * size_of::<Block>()) as u32;
        match self
            .controller
            .submit_chain(self.descriptor_address(0), silence)
        {
            Ok(()) => {
                self.state = State::Running;
                Ok(())
            }
            Err(error) => Err(self.latch(error)),
        }
    }

    /// Start TX after prefill, then observe whole-chain retirement. A caller
    /// that sees a fault must isolate output and drive stop before releasing
    /// clocks or allowing another owner.
    pub fn poll(&mut self) -> Result<Event, Error> {
        if let Some(error) = self.first_fault {
            return Err(error);
        }
        let now = (self.now_us)();
        self.advance(now).map_err(|error| self.latch(error))
    }

    /// Cancel staging or stop after isolating the output. Keep request 2 and
    /// the serializer usable while the suspended channel drains. Retry on
    /// Ok(false). Err(Halt) permanently quarantines this run.
    pub fn stop(&mut self) -> Result<bool, Error> {
        if self.quarantined {
            return Err(Error::Halt);
        }
        if self.state == State::Stopped {
            self.reset();
            return Ok(true);
        }
        let now = (self.now_us)();
        if self.state != State::Aborting {
            self.since = now;
            self.state = State::Aborting;
        }
        if self.controller.halt(Halt::LinkedMutedDrain) {
            self.reset();
            return Ok(true);
        }
        if now.wrapping_sub(self.since) >= CLEANUP_US {
            self.quarantined = true;
            return Err(self.latch(Error::Halt));
        }
        Ok(false)
    }

    fn advance(&mut self, now: u32) -> Result<Event, Error> {
        match self.state {
            State::Running => {
                self.controller.check_chain_prefill()?;
                if self.controller.words()? >= PREFILL_WORDS {
                    self.controller.start_tx()?;
                    self.state = State::Finishing;
                    self.since = now;
                } else {
                    self.check_deadline(now, CLEANUP_US)?;
                }
            }
            State::Finishing => {
                // Until all DMA retirement conditions hold, the sticky bit
                // could describe an in-batch gap or a late EOF observation.
                let complete = self.controller.complete_chain()?;
                if self.controller.underrun() {
                    return Err(Error::Underrun);
                }
                if complete {
                    self.state = State::Draining;
                    self.since = now;
                } else {
                    self.check_deadline(
                        now,
                        self.duration_us(self.frames + BLOCK_FRAMES as u32) + CLEANUP_US,
                    )?;
                }
            }
            State::Draining => {
                self.controller.check_dma()?;
                if self.controller.words()? == 0 {
                    let empty_since = *self.empty_since.get_or_insert(now);
                    // FIFOLR excludes a possible in-flight stereo frame.
                    if now.wrapping_sub(empty_since) >= self.duration_us(2)
                        && self.controller.halt(Halt::Passive)
                    {
                        let frames = self.frames;
                        self.reset();
                        return Ok(Event::Complete { frames });
                    }
                }
                self.check_deadline(now, CLEANUP_US)?;
            }
            _ => {}
        }
        Ok(Event::Pending)
    }

    fn check_preparing(&self) -> Result<(), Error> {
        if self.state != State::Stopped || self.first_fault.is_some() {
            return Err(Error::Busy);
        }
        Ok(())
    }

    fn check_deadline(&self, now: u32, limit: u32) -> Result<(), Error> {
        if now.wrapping_sub(self.since) >= limit {
            return Err(Error::Deadline);
        }
        Ok(())
    }

    fn duration_us(&self, frames: u32) -> u32 {
        (u64::from(frames) * 1_000_000).div_ceil(u64::from(self.rate.hz())) as u32
    }

    fn latch(&mut self, error: Error) -> Error {
        self.first_fault.get_or_insert(error);
        self.state = State::Fault;
        error
    }

    fn reset(&mut self) {
        self.entries = 0;
        self.frames = 0;
        self.empty_since = None;
        self.state = State::Stopped;
    }

    fn descriptor_address(&self, index: usize) -> u32 {
        self.address + (N * size_of::<Block>() + index * size_of::<Descriptor>()) as u32
    }

    #[allow(unsafe_code)]
    fn block(&mut self, index: usize) -> &mut Block {
        // SAFETY: this method is only used in preparation, when all N blocks
        // are unreachable by DMA, and the static storage is exclusively held.
        unsafe { &mut (*addr_of_mut!((*self.storage).blocks))[index] }
    }

    #[allow(unsafe_code)]
    fn describe(&mut self, index: usize, frames: usize, next: u32) {
        let descriptor = Descriptor {
            source: self.address + (index * size_of::<Block>()) as u32,
            destination: TXDR,
            next,
            control: if next == 0 { CONTROL } else { CONTROL | LINK },
            count: (frames * 2) as u32,
            status: 0,
        };
        // SAFETY: the checked index is within pinned storage. Reachability
        // begins only after submit publishes these stores with the DMA barrier.
        unsafe {
            addr_of_mut!((*self.storage).descriptors)
                .cast::<Descriptor>()
                .add(index)
                .write_volatile(descriptor);
        }
    }
}
