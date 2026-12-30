//! Register-level ownership tests. Silicon timing remains a separate gate.
#![allow(unsafe_code)]
extern crate std;

use super::*;
use crate::i2s::dma::controller::{
    BIT, CFG, CH_EN, CKR, CLEAR_TFR, CTL_H, DMACR, FIFO_EMPTY, FIFOLR, LLP, MASK_TFR, RAW_BLOCK,
    RAW_TFR, REQUEST, SAR, SUSPEND, TXCR, XFER,
};
use core::{
    cell::{Cell, RefCell},
    mem::MaybeUninit,
};
use std::{boxed::Box, collections::BTreeMap, rc::Rc};

const BASE: u32 = 0x0301_0000;
const PCM: Block = [[0x1234_0000, 0xfedc_0000]; BLOCK_FRAMES];

#[derive(Clone, Default)]
struct Mmio {
    registers: Rc<RefCell<BTreeMap<u32, u32>>>,
    stall_on_suspend: Rc<Cell<bool>>,
}

impl Mmio {
    fn set(&self, key: u32, value: u32) {
        self.registers.borrow_mut().insert(key, value);
    }
}

impl Registers for Mmio {
    fn read(&mut self, addr: u32) -> u32 {
        self.registers
            .borrow()
            .get(&addr)
            .copied()
            .unwrap_or_default()
    }

    fn write(&mut self, addr: u32, value: u32) {
        match addr {
            CH_EN => self.set(addr, value & BIT),
            CFG if value & SUSPEND != 0 && !self.stall_on_suspend.get() => {
                self.set(addr, value | FIFO_EMPTY);
            }
            MASK_TFR..=0x6000_0330 => self.set(addr, value & BIT),
            CLEAR_TFR..=0x6000_0358 => self.set(RAW_TFR + addr - CLEAR_TFR, 0),
            0x4003_0020 => {
                self.set(FIFOLR, 0);
                self.set(addr, 0);
            }
            _ => self.set(addr, value),
        }
    }
}

struct Fixture {
    _storage: Box<MaybeUninit<Storage<Mmio>>>,
    producer: Producer<Mmio>,
    io: Mmio,
}

impl Fixture {
    fn prefill() -> Self {
        let mut storage = Box::new_uninit();
        let io = Mmio::default();
        io.set(TXCR, 0x401f);
        io.set(CKR, 0x3f);
        let mut producer = unsafe {
            Producer::attach_at(Box::leak(Box::new(io.clone())), storage.as_mut_ptr(), BASE)
                .unwrap()
        };
        unsafe { producer.prefill().unwrap() };
        Self {
            _storage: storage,
            producer,
            io,
        }
    }

    fn start() -> Self {
        let mut f = Self::prefill();
        f.io.set(FIFOLR, 16);
        assert_eq!(unsafe { f.producer.start_when_ready() }, Ok(true));
        f
    }

    fn bank(&mut self) {
        for _ in 0..BLOCKS {
            assert_eq!(self.producer.refill(&PCM, false), BLOCK_FRAMES);
        }
    }

    fn complete(&mut self, fifo: u32, word_adjustment: u32) -> bool {
        self.complete_without_irq(fifo, word_adjustment);
        unsafe { Storage::interrupt_at(self.producer.storage, BASE, || 0) }
    }

    fn complete_without_irq(&self, fifo: u32, word_adjustment: u32) {
        let s = self.producer.shared();
        let current = unsafe { (*s.irq.get()).attempted };
        let terminal = s.terminal(BASE, current);
        self.io.set(CH_EN, 0);
        self.io.set(LLP, 0);
        self.io.set(CFG, 0x840);
        self.io.set(FIFOLR, fifo);
        self.io.set(SAR, terminal.end);
        self.io.set(CTL_H, terminal.words - word_adjustment);
        self.io.set(RAW_BLOCK, BIT);
        self.io.set(RAW_TFR, BIT);
    }

    fn halt_clocked_tail(&mut self) {
        self.io.stall_on_suspend.set(true);
        let before = self.producer.snapshot();
        assert!(!unsafe { self.producer.halt(true) });
        assert_eq!(self.io.read(CFG) & SUSPEND, 0);
        assert_eq!(self.io.read(CH_EN), BIT);
        assert_eq!(self.io.read(DMACR) & REQUEST, REQUEST);
        assert_eq!(self.io.read(XFER), 1);
        self.complete_without_irq(16, 0);
        assert_eq!(self.io.read(CFG) & FIFO_EMPTY, 0);
        assert!(unsafe { self.producer.halt(true) });
        let after = self.producer.snapshot();
        assert_eq!(after.retired, before.retired);
        assert_eq!(after.arms, before.arms);
        assert_eq!(self.io.read(DMACR) & REQUEST, 0);
        assert_eq!(self.io.read(XFER), 0);
        assert_eq!(self.io.read(FIFOLR), 0);
        assert_eq!(self.io.read(RAW_TFR), 0);
    }
}

#[test]
fn credits_rollover_in_order_and_keep_eof_tail_out_of_pcm_count() {
    let mut f = Fixture::start();
    f.bank();
    assert!(f.complete(16, 0)); // One bank remains queued until startup has two.
    assert_eq!(f.producer.snapshot().retired, 0);
    f.bank();
    f.producer.permit_silence(false);
    assert!(f.complete(16, 0));
    assert_eq!(f.producer.refill(&PCM, false), 0);
    assert!(f.complete(16, 0));
    assert_eq!(f.producer.snapshot().retired, 1440);
    f.bank();
    assert!(f.complete(16, 0));
    assert_eq!(f.producer.snapshot().retired, 2880);
    assert_eq!(f.producer.refill(&PCM[..1], true), 1);
    let s = f.producer.shared();
    let bank = s.banks[1].get();
    assert_eq!(
        unsafe {
            (&raw const (*bank).descriptors)
                .cast::<Descriptor>()
                .read()
                .count
        },
        2
    );
    assert!(f.complete(16, 0));
    assert!(!f.producer.snapshot().eof_drained);
    assert!(f.complete(16, 0));
    assert_eq!(f.producer.snapshot().retired, 4321);
    assert!(!f.producer.snapshot().eof_drained);
    assert!(f.complete(16, 0));
    assert!(f.producer.snapshot().eof_drained);
    f.halt_clocked_tail();
}

#[test]
fn refuses_underrun_starvation_and_wrong_terminal_without_returning_credit() {
    for (fifo, adjustment, expected) in [
        (7, 0, Error::Deadline as u32 + 1),
        (16, 2, Error::Deadline as u32 + 1),
    ] {
        let mut f = Fixture::start();
        f.bank();
        f.bank();
        f.producer.permit_silence(false);
        assert!(f.complete(16, 0));
        assert!(!f.complete(fifo, adjustment));
        assert_eq!(f.producer.snapshot().fault, expected);
        assert_eq!(f.producer.snapshot().retired, 0);
        assert_eq!(f.producer.refill(&PCM, false), 0);
        assert_eq!(unsafe { f.producer.halt(false) }, adjustment == 0);
    }
    let mut f = Fixture::start();
    f.bank();
    f.bank();
    f.producer.permit_silence(false);
    assert!(f.complete(16, 0));
    assert!(f.complete(16, 0));
    assert!(!f.complete(16, 0));
    assert_eq!(f.producer.snapshot().fault, Fault::Starved as u32);
    assert_eq!(f.producer.snapshot().retired, 1440);
    assert!(unsafe { f.producer.halt(false) });
    assert_eq!(f.producer.snapshot().fault, Fault::Starved as u32);
}

#[test]
fn stop_and_pause_exit_on_silence_and_halt_before_bank_reuse() {
    let mut f = Fixture::start();
    f.bank();
    f.bank();
    f.producer.permit_silence(false);
    assert!(f.complete(16, 0));
    f.producer.permit_silence(true);
    assert!(f.complete(16, 0));
    assert_eq!(f.producer.snapshot().retired, 1440);
    assert!(!f.producer.snapshot().idle_retired);
    assert!(f.complete(16, 0));
    assert!(f.producer.snapshot().idle_retired);
    assert_eq!(f.producer.snapshot().retired, 1440);
    assert!(!f.producer.snapshot().eof_drained);

    // The successor stays sealed during pause. Resume starts it only
    // after another bank is ready. Stop then drains only that active bank.
    f.bank();
    f.producer.permit_silence(false);
    assert!(f.complete(16, 0));
    f.producer.permit_silence(true);
    assert!(f.complete(16, 0));
    assert_eq!(f.producer.snapshot().retired, 2880);
    assert!(f.complete(16, 0));
    assert!(f.producer.snapshot().idle_retired);
    f.halt_clocked_tail();
    assert!(f.producer.guards_ok());
}

#[test]
fn forced_cleanup_requires_verified_suspend_and_empty_fifo_after_channel_falls() {
    let mut f = Fixture::start();
    f.io.stall_on_suspend.set(true);
    assert!(!unsafe { f.producer.halt(false) });
    assert_ne!(f.io.read(CFG) & SUSPEND, 0);
    // Even a perfect terminal image cannot replace the forced drain witness.
    f.complete_without_irq(16, 0);
    assert!(!unsafe { f.producer.halt(true) });
    f.io.set(CFG, 0x840 | SUSPEND);
    assert!(!unsafe { f.producer.halt(true) });
    assert_eq!(f.io.read(DMACR) & REQUEST, REQUEST);
    assert_eq!(f.io.read(XFER), 1);
    f.io.set(CFG, 0x840 | SUSPEND | FIFO_EMPTY);
    assert!(unsafe { f.producer.halt(false) });
}

#[test]
fn prefill_abort_drains_with_requests_live_before_disabling() {
    let mut f = Fixture::prefill();
    f.io.stall_on_suspend.set(true);
    assert_eq!(f.io.read(XFER), 0);
    assert!(!unsafe { f.producer.halt(false) });
    assert_eq!(f.io.read(CH_EN), BIT);
    assert_eq!(f.io.read(CFG) & SUSPEND, SUSPEND);
    assert_eq!(f.io.read(DMACR) & REQUEST, REQUEST);
    assert_eq!(f.io.read(XFER), 1);
    f.io.stall_on_suspend.set(false);
    assert!(unsafe { f.producer.halt(false) });
    assert_eq!(f.io.read(CH_EN) | f.io.read(DMACR) | f.io.read(XFER), 0);
    assert_eq!(f.producer.snapshot().arms, 0);
}

#[test]
fn live_pause_uses_a_clocked_block_without_retiring_source_frames() {
    let mut f = Fixture::start();
    let zeros = [[0; 2]; BLOCK_FRAMES];
    f.producer.refill_live(&PCM, BLOCK_FRAMES, false);
    f.producer.refill_live(&zeros, 0, false);
    f.producer.permit_silence(false);
    assert!(f.complete(16, 0));
    assert!(f.complete(16, 0));
    assert_eq!(f.producer.snapshot().retired, BLOCK_FRAMES as u32);
    assert!(!f.producer.snapshot().idle_retired);
    assert_eq!(f.io.read(LLP), descriptor_address::<Mmio>(BASE, 1, 0));
    f.producer.refill_live(&PCM, BLOCK_FRAMES, false);
    assert!(f.complete(16, 0));
    assert_eq!(f.producer.snapshot().retired, BLOCK_FRAMES as u32);
    assert!(!f.producer.snapshot().eof_drained);
    f.producer.refill_live(&zeros, 0, true);
    assert!(f.complete(16, 0));
    assert_eq!(f.producer.snapshot().retired, 2 * BLOCK_FRAMES as u32);
    assert!(f.complete(16, 0));
    assert!(f.producer.snapshot().eof_drained);
}

#[test]
fn low_reserve_publishes_complete_blocks_before_the_next_irq() {
    for blocks in 1..BLOCKS {
        let mut f = Fixture::start();
        f.bank();
        f.bank();
        f.producer.permit_silence(false);
        assert!(f.complete(16, 0));
        assert!(f.complete(16, 0));
        assert_eq!(f.producer.refill_with_reserve(&PCM[..100], false, 0), 0);
        for i in 0..blocks {
            let remaining = (blocks - i) * BLOCK_FRAMES - 1;
            assert_eq!(
                f.producer.refill_with_reserve(&PCM, false, remaining),
                BLOCK_FRAMES
            );
        }
        // The decoder is still waiting for input at this boundary. No
        // silence descriptor, repeated bank or artificial EOF is allowed.
        let s = f.producer.shared();
        let bank = s.banks[0].get();
        assert_eq!(unsafe { (*bank).descriptors[blocks - 1].next }, 0);
        assert!(f.complete(16, 0));
        assert_eq!(f.producer.snapshot().retired, 2880);
        f.bank();
        assert!(f.complete(16, 0));
        let snapshot = f.producer.snapshot();
        assert_eq!(snapshot.retired, (2880 + blocks * BLOCK_FRAMES) as u32);
        assert_eq!(snapshot.fault, 0);
        assert!(!snapshot.eof_drained);
        f.halt_clocked_tail();
    }
}

#[test]
fn staged_successor_cannot_be_reached_before_publication() {
    for publish in [false, true] {
        let mut f = Fixture::start();
        f.bank();
        f.bank();
        f.producer.permit_silence(false);
        assert!(f.complete(16, 0));
        assert!(f.complete(16, 0));
        assert_eq!(f.producer.snapshot().retired, 1440);

        // Bank 0 is private again. Its old three-block list must not
        // become reachable while the replacement is only partly built.
        let first = [[0x1357_0000, 0x2468_0000]; BLOCK_FRAMES];
        let last = [[0xaaaa_0000, 0x5555_0000]; BLOCK_FRAMES];
        assert_eq!(f.producer.refill(&first, false), BLOCK_FRAMES);
        let arms = f.producer.snapshot().arms;
        assert_eq!(f.io.read(LLP), descriptor_address::<Mmio>(BASE, 1, 0));
        assert_eq!(f.producer.shared().ready[0].load(Acquire), FREE);
        if publish {
            assert_eq!(
                f.producer.refill_with_reserve(&last, false, 0),
                BLOCK_FRAMES
            );
            assert_eq!(
                f.producer.shared().ready[0].load(Acquire),
                READY | (2 * BLOCK_FRAMES) as u32
            );
            let bank = f.producer.shared().banks[0].get();
            unsafe {
                let bank = &*bank;
                assert_eq!(bank.pcm[..2], [first, last]);
                assert_eq!(
                    bank.descriptors[0].next,
                    descriptor_address::<Mmio>(BASE, 0, 1)
                );
                assert_eq!(bank.descriptors[1].next, 0);
                assert_eq!(bank.descriptors[1].count, (2 * BLOCK_FRAMES) as u32);
            }
        }

        assert_eq!(f.complete(16, 0), publish);
        let snapshot = f.producer.snapshot();
        if publish {
            assert_eq!(f.io.read(LLP), descriptor_address::<Mmio>(BASE, 0, 0));
            assert_eq!(snapshot.arms, arms + 1);
            assert_eq!(snapshot.retired, 2880);
            assert_eq!(snapshot.fault, 0);
            assert_eq!(f.producer.refill(&PCM, true), BLOCK_FRAMES);
            assert!(f.complete(16, 0));
            assert_eq!(f.producer.snapshot().retired, 3840);
        } else {
            assert_eq!(f.io.read(LLP), 0);
            assert_eq!(f.io.read(CH_EN), 0);
            assert_eq!(snapshot.arms, arms);
            assert_eq!(snapshot.retired, 1440);
            assert_eq!(snapshot.fault, Fault::Starved as u32);
            assert_eq!(f.producer.refill_with_reserve(&last, false, 0), 0);
        }
        assert!(unsafe { f.producer.halt(false) });
        assert!(f.producer.guards_ok());
    }
}

#[test]
fn rearm_deadline_overrun_withholds_credit_and_requires_safe_halt() {
    for elapsed in [REARM_TICKS, REARM_TICKS + 1] {
        let mut f = Fixture::start();
        f.bank();
        f.bank();
        f.producer.permit_silence(false);
        assert!(f.complete(16, 0));
        let arms = f.producer.snapshot().arms;
        f.complete_without_irq(16, 0);

        // The 24-bit downcounter wraps during this IRQ. Both schedules
        // reach channel enable, but only the one in budget returns credit.
        let ticks = Cell::new(1u32);
        let in_budget = elapsed == REARM_TICKS;
        assert_eq!(
            unsafe {
                Storage::interrupt_at(f.producer.storage, BASE, || {
                    ticks.replace(1u32.wrapping_sub(elapsed) & TICK_MASK)
                })
            },
            in_budget
        );
        assert_eq!(f.io.read(CH_EN), BIT);
        assert_eq!(f.io.read(LLP), descriptor_address::<Mmio>(BASE, 1, 0));
        let snapshot = f.producer.snapshot();
        if in_budget {
            assert_eq!(snapshot.arms, arms + 1);
            assert_eq!(snapshot.retired, 1440);
            assert_eq!(snapshot.peak_ticks, REARM_TICKS);
            assert!(f.producer.available());
        } else {
            assert_eq!(snapshot.arms, arms);
            assert_eq!(snapshot.retired, 0);
            assert_eq!(snapshot.fault, Error::Deadline as u32 + 1);
            assert!(!f.producer.available());
            f.io.stall_on_suspend.set(true);
            assert!(!unsafe { f.producer.halt(false) });
            assert_eq!(f.io.read(CH_EN), BIT);
            assert_eq!(f.io.read(DMACR) & REQUEST, REQUEST);
            assert_eq!(f.io.read(XFER), 1);
            f.io.stall_on_suspend.set(false);
        }
        assert!(unsafe { f.producer.halt(false) });
        assert_eq!(
            f.io.read(CH_EN) | (f.io.read(DMACR) & REQUEST) | f.io.read(XFER),
            0
        );
        assert_eq!(f.producer.snapshot().retired, snapshot.retired);
        assert_eq!(f.producer.snapshot().fault, snapshot.fault);
        assert!(f.producer.guards_ok());
    }
}
