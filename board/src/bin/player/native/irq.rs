//! Dedicated DMAC1 exception takeover for high-rate FLAC. The only time
//! PRIMASK is open is between successful prefill and IRQ disarm. No mutable
//! globals live in the image; the context has a fixed address in SYSRAM0.

use super::timing::{self, Mmio, now_us, ticks};
use core::arch::asm;
use opendac_board::{
    i2s::dma::{
        Error, Rate, State,
        chain::rolling::{Fault, Producer, Snapshot},
    },
    panel_bus::Registers,
};

pub(super) type Storage = opendac_board::i2s::dma::chain::rolling::Storage<Mmio>;

const IRQ: u32 = 1 << 6;
const ISER: u32 = 0xe000_e100;
const ICER: u32 = 0xe000_e180;
const ISPR: u32 = 0xe000_e200;
const ICPR: u32 = 0xe000_e280;
const MASK_TFR: u32 = 0x6000_0310;
const MASK_ERR: u32 = 0x6000_0330;
const CH: u32 = 1 << 5;
const WE: u32 = CH << 8;
const CLEANUP_US: u32 = 2_000;

pub(super) struct Stream {
    pub producer: Producer<Mmio>,
    state: State,
    at: u32,
    arms: u32,
    fault: u32,
    limit: u32,
    owned_irq: bool,
}

impl Stream {
    /// SAFETY: Native player owns the arena, DMA, codec and clocks.
    pub(super) unsafe fn attach(io: &'static mut Mmio, rate: Rate) -> Result<Self, Error> {
        if !quiet() {
            return Err(Error::Busy);
        }
        let producer = unsafe { Producer::attach(io, storage())? };
        Ok(Self {
            producer,
            state: State::Stopped,
            at: 0,
            arms: 0,
            fault: 0,
            limit: 1_920_000_000u32.div_ceil(rate.hz()) + CLEANUP_US,
            owned_irq: false,
        })
    }

    pub(super) fn state(&self) -> State {
        self.state
    }

    pub(super) fn service(&mut self) -> Result<Snapshot, u32> {
        if self.fault != 0 {
            return Err(self.fault);
        }
        if !stack_guards_ok() || !self.producer.guards_ok() {
            return Err(self.latch(Fault::Guard as u32));
        }
        let now = now_us();
        let err = |e: Error| e as u32 + 1;
        let result = match self.state {
            State::Stopped => {
                // IRQ still closed. Claim the channel and submit permanent silence.
                self.at = now;
                self.state = State::Running;
                unsafe { self.producer.prefill() }.map_err(err)
            }
            State::Running => match unsafe { self.producer.start_when_ready() }.map_err(err) {
                Ok(true) => {
                    if self.enable() {
                        self.state = State::Finishing;
                        self.at = now;
                        Ok(())
                    } else {
                        Err(Fault::IrqSetup as u32)
                    }
                }
                Ok(false) if now.wrapping_sub(self.at) < 2_000 => Ok(()),
                Ok(false) => Err(err(Error::Deadline)),
                Err(code) => Err(code),
            },
            State::Finishing => Ok(()),
            _ => Err(err(Error::Configuration)),
        };
        if let Err(code) = result {
            return Err(self.latch(code));
        }
        let snapshot = self.producer.snapshot();
        if snapshot.fault != 0 {
            return Err(self.latch(snapshot.fault));
        }
        if snapshot.arms != self.arms {
            self.at = now;
            self.arms = snapshot.arms;
        } else if self.state == State::Finishing && now.wrapping_sub(self.at) >= self.limit {
            return Err(self.latch(err(Error::Deadline)));
        }
        Ok(snapshot)
    }

    pub(super) fn fault_zeros(&mut self) -> bool {
        // Both ordinary latch and IRQ error processing leave delivery closed.
        self.disarm();
        !self.owned_irq && unsafe { self.producer.fault_zeros() }
    }

    pub(super) fn abort(&mut self) -> Result<bool, Error> {
        self.disarm();
        if self.owned_irq {
            return Err(Error::Halt);
        }
        let now = now_us();
        match self.state {
            State::Finishing => {
                self.at = now;
                self.state = State::Draining;
            }
            State::Draining | State::Aborting => {}
            _ => {
                self.at = now;
                self.state = State::Aborting;
            }
        }
        if self.state == State::Draining && now.wrapping_sub(self.at) >= self.limit {
            self.at = now;
            self.state = State::Aborting;
        }
        // IRQ can no longer rearm. Leave TX and requests live so the
        // finite arm can retire before forcing a suspended FIFO drain.
        if unsafe { self.producer.halt(self.state == State::Draining) } {
            return if stack_guards_ok() && self.producer.guards_ok() {
                Ok(true)
            } else {
                Err(Error::Halt)
            };
        }
        if self.state == State::Aborting && now_us().wrapping_sub(self.at) >= CLEANUP_US {
            return Err(Error::Halt);
        }
        Ok(false)
    }

    pub(super) fn halt_detail(&self) -> u32 {
        // Called only after abort disarmed IRQ.
        unsafe { self.producer.halt_detail() }
    }

    fn latch(&mut self, fault: u32) -> u32 {
        self.disarm();
        self.fault = fault;
        self.state = State::Fault;
        fault
    }

    fn enable(&mut self) -> bool {
        if !quiet() {
            return false;
        }
        self.owned_irq = true;
        Mmio.write(MASK_TFR, WE | CH);
        Mmio.write(MASK_ERR, WE | CH);
        Mmio.write(ISER, IRQ);
        sync();
        if Mmio.read(MASK_TFR) & CH == 0
            || Mmio.read(MASK_ERR) & CH == 0
            || Mmio.read(ISER) & IRQ == 0
        {
            return false;
        }
        // All other delivery was verified closed immediately before activation.
        unsafe { asm!("cpsie i", "isb", options(nostack, preserves_flags)) };
        true
    }

    pub(super) fn disarm(&mut self) {
        if self.owned_irq {
            unsafe { asm!("cpsid i", options(nostack, preserves_flags)) };
            Mmio.write(ICER, IRQ);
            Mmio.write(MASK_TFR, WE);
            Mmio.write(MASK_ERR, WE);
            sync();
            Mmio.write(ICPR, IRQ);
            sync();
            self.owned_irq = Mmio.read(ISER) & IRQ != 0
                || (Mmio.read(MASK_TFR) | Mmio.read(MASK_ERR)) & CH != 0
                || Mmio.read(ISPR) & IRQ != 0;
        }
    }
}

fn storage() -> *mut Storage {
    // The DMA union is the first field of Scratch, at the start of Arena.
    timing::arena().cast()
}

#[inline(never)]
fn stack_guards_ok() -> bool {
    unsafe extern "C" {
        static __stack_floor: [u32; 8];
        static __engine_psp_floor: [u32; 8];
    }
    // Reset paints both stacks. Keep the first 32 bytes of each as a
    // canary so a lost margin stops DMA service before any further rearm.
    [&raw const __stack_floor, &raw const __engine_psp_floor]
        .into_iter()
        .all(|floor| {
            // SAFETY: each symbol starts an aligned linker-reserved stack.
            (0..8)
                .all(|word| unsafe { floor.cast::<u32>().add(word).read_volatile() } == 0xa5a5_a5a5)
        })
}

fn quiet() -> bool {
    let (primask, basepri, faultmask): (u32, u32, u32);
    unsafe {
        asm!(
            "mrs {0}, primask", "mrs {1}, basepri", "mrs {2}, faultmask",
            out(reg) primask, out(reg) basepri, out(reg) faultmask,
            options(nostack, preserves_flags),
        )
    };
    let banks = (Mmio.read(0xe000_e004) & 15) + 1;
    primask == 1
        && basepri == 0
        && faultmask == 0
        && banks <= 8
        && Mmio.read(0xe000_e010) & 2 == 0
        && Mmio.read(0xe000_ed04) & 0x9400_01ff == 0
        && (0..banks).all(|bank| Mmio.read(ISER + bank * 4) == 0)
        && Mmio.read(ISPR) & IRQ == 0
}

fn sync() {
    unsafe { asm!("dsb", "isb", options(nostack, preserves_flags)) };
}

#[unsafe(no_mangle)]
extern "C" fn engine_dma_irq() {
    let raw = Mmio.read(0x6000_02c0) | Mmio.read(0x6000_02e0);
    if raw & CH != 0 && (!stack_guards_ok() || !unsafe { Storage::interrupt(storage(), ticks) }) {
        // Disarm the line immediately. Foreground restores the masks before
        // cleanup and sees the original fault even if halt later times out.
        Mmio.write(ICER, IRQ);
        sync();
    }
}
