//! Foreground-built finite lists with IRQ-owned retirement and rearm.
//! Publication and bank credit use Release/Acquire; only the IRQ accesses
//! the controller after prefill until the caller closes IRQ delivery.

use super::{
    BLOCK_FRAMES, Block, CONTROL, Controller, Descriptor, Error, Halt, LINK, PREFILL_WORDS,
    Registers, TXDR,
};
use core::{
    cell::UnsafeCell,
    mem::offset_of,
    sync::atomic::{
        AtomicU32,
        Ordering::{Acquire, Relaxed, Release},
    },
};

const BLOCKS: usize = 3;
const SILENCE: usize = 2;
const FREE: u32 = 0;
const EOF: u32 = 1 << 31;
const READY: u32 = 1 << 30;
const GUARD: u32 = 0xd3c5_a96e;
const SETTLE_TICKS: u32 = 8 * 48;
const REARM_TICKS: u32 = 25 * 48;
const TICK_MASK: u32 = (1 << 24) - 1;

#[repr(C)]
struct Bank {
    pcm: [Block; BLOCKS],
    descriptors: [Descriptor; BLOCKS + 1],
    terminal: Terminal,
}

#[derive(Clone, Copy)]
struct Terminal {
    end: u32,
    words: u32,
}

#[repr(C)]
pub struct Storage<R: 'static> {
    low: [u32; 8],
    banks: [UnsafeCell<Bank>; 2],
    silence: UnsafeCell<Block>,
    idle: UnsafeCell<Descriptor>,
    irq: UnsafeCell<Irq<R>>,
    ready: [AtomicU32; 2],
    permit_idle: AtomicU32,
    retired: AtomicU32,
    arms: AtomicU32,
    idle_retired: AtomicU32,
    eof_drained: AtomicU32,
    fault: AtomicU32,
    peak_ticks: AtomicU32,
    low_fifo: AtomicU32,
    high: [u32; 8],
}

struct Irq<R: 'static> {
    controller: Controller<'static, R>,
    active: usize,
    attempted: usize,
    next: usize,
    eof: bool,
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    Starved = 10,
    Guard,
    IrqSetup,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Snapshot {
    pub arms: u32,
    pub retired: u32,
    pub idle_retired: bool,
    pub eof_drained: bool,
    pub fault: u32,
    pub peak_ticks: u32,
    pub min_fifo: u32,
}

pub struct Producer<R: 'static> {
    storage: *mut Storage<R>,
    address: u32,
    bank: usize,
    blocks: usize,
    frames: usize,
    last: usize,
    eof: bool,
}

impl<R: Registers + 'static> Producer<R> {
    /// # Safety
    ///
    /// Reserve all storage, including across unconfirmed halt, and satisfy
    /// [super::Chain::attach]'s MMIO/clock/DMA requirements. Storage may be
    /// uninitialized. Exclude IRQ until prefill succeeds and exclude it again
    /// before invoking halt or reusing the arena. Only one Core A foreground
    /// producer may access the returned handle.
    #[allow(unsafe_code)]
    pub unsafe fn attach(io: &'static mut R, storage: *mut Storage<R>) -> Result<Self, Error> {
        let address = u32::try_from(storage.addr()).map_err(|_| Error::Memory)?;
        unsafe { Self::attach_at(io, storage, address) }
    }

    #[allow(unsafe_code)]
    unsafe fn attach_at(
        io: &'static mut R,
        storage: *mut Storage<R>,
        address: u32,
    ) -> Result<Self, Error> {
        let ram = crate::memory::SYSRAM0;
        if !address.is_multiple_of(align_of::<Storage<R>>() as u32)
            || address < ram.start
            || address > ram.end - size_of::<Storage<R>>() as u32
        {
            return Err(Error::Memory);
        }
        let controller = Controller::attach(io)?;
        // SAFETY: the entire aligned arena is exclusively owned under the
        // caller's contract. Initialize in place to avoid a stack-sized copy.
        unsafe {
            (&raw mut (*storage).low).write([GUARD; 8]);
            (&raw mut (*storage).high).write([GUARD; 8]);
            (&raw mut (*storage).banks).write_bytes(0, 1);
            UnsafeCell::raw_get(&raw const (*storage).silence).write_bytes(0, 1);
            UnsafeCell::raw_get(&raw const (*storage).irq).write(Irq {
                controller,
                active: SILENCE,
                attempted: SILENCE,
                next: 0,
                eof: false,
            });
            (&raw mut (*storage).ready).write([AtomicU32::new(FREE), AtomicU32::new(FREE)]);
            (&raw mut (*storage).permit_idle).write(AtomicU32::new(1));
            (&raw mut (*storage).retired).write(AtomicU32::new(0));
            (&raw mut (*storage).arms).write(AtomicU32::new(0));
            (&raw mut (*storage).idle_retired).write(AtomicU32::new(0));
            (&raw mut (*storage).eof_drained).write(AtomicU32::new(0));
            (&raw mut (*storage).fault).write(AtomicU32::new(0));
            (&raw mut (*storage).peak_ticks).write(AtomicU32::new(0));
            (&raw mut (*storage).low_fifo).write(AtomicU32::new(32));
        }
        let producer = Self {
            storage,
            address,
            bank: 0,
            blocks: 0,
            frames: 0,
            last: 0,
            eof: false,
        };
        unsafe {
            UnsafeCell::raw_get(&raw const (*storage).idle).write(describe(
                producer.zero(),
                0,
                BLOCK_FRAMES,
            ))
        };
        Ok(producer)
    }

    pub fn permit_silence(&self, allowed: bool) {
        self.shared().permit_idle.store(u32::from(allowed), Release);
    }

    pub fn snapshot(&self) -> Snapshot {
        let s = self.shared();
        Snapshot {
            arms: s.arms.load(Acquire),
            retired: s.retired.load(Acquire),
            idle_retired: s.idle_retired.load(Acquire) != 0,
            eof_drained: s.eof_drained.load(Acquire) != 0,
            fault: s.fault.load(Acquire),
            peak_ticks: s.peak_ticks.load(Relaxed),
            min_fifo: s.low_fifo.load(Relaxed),
        }
    }

    pub fn guards_ok(&self) -> bool {
        let s = self.shared();
        s.low == [GUARD; 8] && s.high == [GUARD; 8]
    }

    /// Preserve the caller's staged PCM when the next bank is still owned.
    /// A short block is accepted only as the final block of EOF.
    #[allow(unsafe_code)]
    pub fn refill(&mut self, pcm: &[[u32; 2]], eof: bool) -> usize {
        self.refill_with_reserve(pcm, eof, BLOCK_FRAMES)
    }

    /// When another full block isn't buffered, make the complete blocks
    /// available to the IRQ now. Never hand off a partial non-EOF block.
    pub fn refill_with_reserve(&mut self, pcm: &[[u32; 2]], eof: bool, remaining: usize) -> usize {
        if pcm.is_empty()
            || pcm.len() > BLOCK_FRAMES
            || (pcm.len() < BLOCK_FRAMES && !eof)
            || !self.available()
        {
            return 0;
        }
        self.write_block(
            pcm,
            pcm.len(),
            eof,
            eof || self.blocks + 1 == BLOCKS || remaining < BLOCK_FRAMES,
        );
        pcm.len()
    }

    pub fn available(&self) -> bool {
        !self.eof
            && self.shared().ready[self.bank].load(Acquire) == FREE
            && self.shared().fault.load(Acquire) == 0
    }

    /// Live sources publish one block per bank to bound the control delay.
    /// A pause publishes a full zero block with no source frames retired.
    pub fn refill_live(&mut self, pcm: &Block, frames: usize, eof: bool) {
        debug_assert!(self.blocks == 0 && frames <= BLOCK_FRAMES);
        if !self.available() {
            return;
        }
        if eof && frames == 0 {
            self.publish(true);
        } else {
            let wire = if eof { frames } else { BLOCK_FRAMES };
            self.write_block(&pcm[..wire], frames, eof, true);
        }
    }

    #[allow(unsafe_code)]
    fn write_block(&mut self, pcm: &[[u32; 2]], frames: usize, eof: bool, publish: bool) {
        let entry = self.blocks;
        let block =
            bank_address::<R>(self.address, self.bank) + (entry * size_of::<Block>()) as u32;
        let next = if publish && !eof {
            0
        } else {
            descriptor_address::<R>(self.address, self.bank, entry + 1)
        };
        // SAFETY: the bank has been credited and is private up to publication.
        // Initialize the exact source frames that the descriptor transfers.
        unsafe {
            let bank = (*self.storage).banks[self.bank].get();
            let out = (&raw mut (*bank).pcm)
                .cast::<[u32; 2]>()
                .add(entry * BLOCK_FRAMES);
            core::ptr::copy_nonoverlapping(pcm.as_ptr(), out, pcm.len());
            (&raw mut (*bank).descriptors)
                .cast::<Descriptor>()
                .add(entry)
                .write_volatile(describe(block, next, pcm.len()));
        }
        self.blocks += 1;
        self.frames += frames;
        self.last = pcm.len();
        if publish {
            self.publish(eof);
        }
    }

    /// Finish an exactly aligned stream, including the empty stream. A
    /// zero-frame EOF marker uses the permanent silence list.
    #[allow(unsafe_code)]
    pub fn finish(&mut self) -> bool {
        if self.eof {
            return true;
        }
        if self.shared().ready[self.bank].load(Acquire) != FREE {
            return false;
        }
        if self.blocks != 0 {
            let entry = self.blocks - 1;
            let source =
                bank_address::<R>(self.address, self.bank) + (entry * size_of::<Block>()) as u32;
            // SAFETY: the staging bank is still private.
            unsafe {
                let bank = (*self.storage).banks[self.bank].get();
                (&raw mut (*bank).descriptors)
                    .cast::<Descriptor>()
                    .add(entry)
                    .write_volatile(describe(
                        source,
                        descriptor_address::<R>(self.address, self.bank, entry + 1),
                        self.last,
                    ));
            }
        }
        self.publish(true);
        true
    }

    #[allow(unsafe_code)]
    fn publish(&mut self, eof: bool) {
        if self.blocks != 0 {
            let (source, count) = if eof {
                (self.zero(), BLOCK_FRAMES)
            } else {
                (
                    bank_address::<R>(self.address, self.bank)
                        + ((self.blocks - 1) * size_of::<Block>()) as u32,
                    self.last,
                )
            };
            let words = (count * 2) as u32;
            // SAFETY: private metadata becomes immutable until credit.
            unsafe {
                let bank = (*self.storage).banks[self.bank].get();
                if eof {
                    (&raw mut (*bank).descriptors)
                        .cast::<Descriptor>()
                        .add(self.blocks)
                        .write_volatile(describe(source, 0, count));
                }
                (&raw mut (*bank).terminal).write(Terminal {
                    end: source + words * 4,
                    words,
                });
            }
        }
        self.shared().ready[self.bank].store(
            READY | if eof { EOF } else { 0 } | self.frames as u32,
            Release,
        );
        self.eof = eof;
        self.bank ^= 1;
        self.blocks = 0;
        self.frames = 0;
    }

    fn zero(&self) -> u32 {
        self.address + offset_of!(Storage<R>, silence) as u32
    }

    /// # Safety
    /// IRQ delivery is closed and the transport has not submitted before.
    #[allow(unsafe_code)]
    pub unsafe fn prefill(&mut self) -> Result<(), Error> {
        let first = self.address + offset_of!(Storage<R>, idle) as u32;
        unsafe {
            (*(*self.storage).irq.get())
                .controller
                .submit_chain(first, self.zero())
        }
    }

    /// # Safety
    /// IRQ delivery is closed. Prefill has already been submitted.
    #[allow(unsafe_code)]
    pub unsafe fn start_when_ready(&mut self) -> Result<bool, Error> {
        let controller = unsafe { &mut (*(*self.storage).irq.get()).controller };
        controller.check_chain_prefill()?;
        if controller.words()? < PREFILL_WORDS {
            return Ok(false);
        }
        controller.start_tx()?;
        self.shared().arms.store(1, Release);
        Ok(true)
    }

    /// # Safety
    /// Keep IRQ delivery closed and satisfy isolation and lifetime conditions
    /// from [super::Chain::stop]. Call only after prefill was attempted.
    #[allow(unsafe_code)]
    pub unsafe fn halt(&mut self, wait: bool) -> bool {
        let irq = unsafe { &mut *(*self.storage).irq.get() };
        // Attempt the exact rolling witness before generic stop can suspend.
        // A failing proof never gives foreground a bank credit.
        let terminal = self.shared().terminal(self.address, irq.attempted);
        irq.controller
            .rolling_quiesce(terminal.end, terminal.words, wait)
            && irq.controller.halt(Halt::LinkedMutedDrain)
    }

    /// # Safety
    /// IRQ delivery is closed and the caller owns fault cleanup.
    #[allow(unsafe_code)]
    pub unsafe fn fault_zeros(&mut self) -> bool {
        let irq = unsafe { &mut *(*self.storage).irq.get() };
        let terminal = self.shared().terminal(self.address, irq.attempted);
        irq.controller
            .rolling_quiesce(terminal.end, terminal.words, false)
            && irq.controller.feed_fault_zeros()
    }

    /// # Safety
    /// IRQ delivery is closed.
    #[allow(unsafe_code)]
    pub unsafe fn halt_detail(&self) -> u32 {
        unsafe { (*(*self.storage).irq.get()).controller.halt_detail() }
    }

    #[allow(unsafe_code)]
    fn shared(&self) -> &Storage<R> {
        // SAFETY: only access initialized individual fields. Banks, DMA
        // descriptors and IRQ context are kept in distinct UnsafeCells.
        unsafe { &*self.storage }
    }
}

impl<R: Registers + 'static> Storage<R> {
    fn terminal(&self, address: u32, bank: usize) -> Terminal {
        let words = (BLOCK_FRAMES * 2) as u32;
        if bank == SILENCE {
            return Terminal {
                end: address + offset_of!(Self, silence) as u32 + words * 4,
                words,
            };
        }
        // SAFETY: active bank metadata was acquired and has not been credited.
        #[allow(unsafe_code)]
        unsafe {
            (&raw const (*self.banks[bank].get()).terminal).read()
        }
    }

    /// Service one IRQ. False means mask delivery and notify foreground.
    ///
    /// # Safety
    /// Storage and controller are initialized and IRQ exclusively owns the
    /// controller. This handler cannot nest. ticks reads a wrapping
    /// downcounter running at 48 MHz with a 24-bit period.
    #[allow(unsafe_code)]
    pub unsafe fn interrupt(storage: *mut Self, ticks: impl Fn() -> u32) -> bool {
        unsafe { Self::interrupt_at(storage, storage.addr() as u32, ticks) }
    }

    #[allow(unsafe_code)]
    unsafe fn interrupt_at(storage: *mut Self, address: u32, ticks: impl Fn() -> u32) -> bool {
        let s = unsafe { &*storage };
        let irq = unsafe { &mut *s.irq.get() };
        let result = s.advance(irq, address, ticks);
        if let Err(code) = result {
            s.fault.store(code, Release);
        }
        result.is_ok()
    }

    fn advance(&self, irq: &mut Irq<R>, address: u32, ticks: impl Fn() -> u32) -> Result<(), u32> {
        let start = ticks();
        let elapsed = || start.wrapping_sub(ticks()) & TICK_MASK;
        let error = |e: Error| e as u32 + 1;
        let terminal = self.terminal(address, irq.active);
        for _ in 0..8 {
            if irq
                .controller
                .rolling_retire(terminal.end, terminal.words, true)
                .map_err(error)?
            {
                return self.rotate(irq, address, elapsed);
            }
            if elapsed() >= SETTLE_TICKS {
                break;
            }
        }
        Err(error(Error::Deadline))
    }

    #[allow(unsafe_code)]
    fn rotate(&self, irq: &mut Irq<R>, address: u32, elapsed: impl Fn() -> u32) -> Result<(), u32> {
        let error = |e: Error| e as u32 + 1;
        let next = self.ready[irq.next].load(Acquire);
        let next_frames = next & !(READY | EOF);
        let idle = irq.active == SILENCE;
        let permit_idle = self.permit_idle.load(Acquire) != 0;
        let start_pcm = !permit_idle
            && next != FREE
            && (!idle || next & EOF != 0 || self.ready[irq.next ^ 1].load(Acquire) != FREE);
        let idle_allowed = irq.eof || permit_idle;
        if !start_pcm && !idle && !idle_allowed {
            return Err(Fault::Starved as u32);
        }

        let zero = address + offset_of!(Self, silence) as u32;
        let send_pcm = start_pcm && (next_frames != 0 || next & EOF == 0);
        irq.attempted = if send_pcm { irq.next } else { SILENCE };
        let first = if send_pcm {
            descriptor_address::<R>(address, irq.next, 0)
        } else {
            // DMAC may set DONE/count in its descriptor. Rewrite only
            // after verified retirement of the preceding arm.
            unsafe {
                self.idle
                    .get()
                    .write_volatile(describe(zero, 0, BLOCK_FRAMES))
            };
            address + offset_of!(Self, idle) as u32
        };
        let words = irq.controller.rolling_rearm(first, zero).map_err(error)? as u32;
        let latency = elapsed();
        if latency > REARM_TICKS {
            return Err(error(Error::Deadline));
        }

        if !idle {
            let former = self.ready[irq.active].load(Relaxed);
            let frames = former & !(READY | EOF);
            self.retired
                .store(self.retired.load(Relaxed).saturating_add(frames), Release);
            self.ready[irq.active].store(FREE, Release);
        }
        irq.active = if send_pcm { irq.next } else { SILENCE };
        if start_pcm {
            irq.eof |= next & EOF != 0;
            if !send_pcm {
                self.ready[irq.next].store(FREE, Release);
            }
            irq.next ^= 1;
        }
        let idle_retired = idle && !start_pcm;
        self.idle_retired.store(u32::from(idle_retired), Release);
        if idle_retired && irq.eof {
            self.eof_drained.store(1, Release);
        }
        self.peak_ticks
            .store(self.peak_ticks.load(Relaxed).max(latency), Relaxed);
        self.low_fifo
            .store(self.low_fifo.load(Relaxed).min(words), Relaxed);
        self.arms
            .store(self.arms.load(Relaxed).wrapping_add(1), Release);
        Ok(())
    }
}

fn bank_address<R: 'static>(base: u32, bank: usize) -> u32 {
    base + (offset_of!(Storage<R>, banks) + bank * size_of::<Bank>()) as u32
}

fn descriptor_address<R: 'static>(base: u32, bank: usize, entry: usize) -> u32 {
    bank_address::<R>(base, bank)
        + (offset_of!(Bank, descriptors) + entry * size_of::<Descriptor>()) as u32
}

fn describe(source: u32, next: u32, frames: usize) -> Descriptor {
    Descriptor {
        source,
        destination: TXDR,
        next,
        control: CONTROL | if next == 0 { 0 } else { LINK },
        count: (frames * 2) as u32,
        status: 0,
    }
}

#[cfg(test)]
#[path = "rolling_tests.rs"]
mod tests;
