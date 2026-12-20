//! Register-level ownership tests. Silicon timing remains a separate gate.
#![allow(unsafe_code)]
extern crate std;

use super::*;
use crate::i2s::dma::controller::{
    BIT, CFG, CH_EN, CKR, CLEAR_TFR, CTL_H, FIFO_EMPTY, FIFOLR, LLP, MASK_TFR, RAW_BLOCK, RAW_TFR,
    SAR, SUSPEND, TXCR,
};
use core::{cell::RefCell, mem::MaybeUninit};
use std::{boxed::Box, collections::BTreeMap, rc::Rc};

const BASE: u32 = 0x0301_0000;
const PCM: Block = [[0x1234_0000, 0xfedc_0000]; BLOCK_FRAMES];

#[derive(Clone, Default)]
struct Mmio(Rc<RefCell<BTreeMap<u32, u32>>>);

impl Mmio {
    fn set(&self, key: u32, value: u32) {
        self.0.borrow_mut().insert(key, value);
    }
}

impl Registers for Mmio {
    fn read(&mut self, addr: u32) -> u32 {
        self.0.borrow().get(&addr).copied().unwrap_or_default()
    }

    fn write(&mut self, addr: u32, value: u32) {
        match addr {
            CH_EN => self.set(addr, value & BIT),
            CFG if value & SUSPEND != 0 => self.set(addr, value | FIFO_EMPTY),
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
    fn start() -> Self {
        let mut storage = Box::new_uninit();
        let io = Mmio::default();
        io.set(TXCR, 0x401f);
        io.set(CKR, 0x3f);
        let mut producer = unsafe {
            Producer::attach_at(Box::leak(Box::new(io.clone())), storage.as_mut_ptr(), BASE)
                .unwrap()
        };
        unsafe { producer.prefill().unwrap() };
        io.set(FIFOLR, 16);
        assert_eq!(unsafe { producer.start_when_ready() }, Ok(true));
        Self {
            _storage: storage,
            producer,
            io,
        }
    }

    fn bank(&mut self) {
        for _ in 0..BLOCKS {
            assert_eq!(self.producer.refill(&PCM, false), BLOCK_FRAMES);
        }
    }

    fn complete(&mut self, fifo: u32, word_adjustment: u32) -> bool {
        let s = self.producer.shared();
        let current = unsafe { (*s.irq.get()).active };
        let terminal = s.terminal(BASE, current);
        self.io.set(CH_EN, 0);
        self.io.set(LLP, 0);
        self.io.set(CFG, 0x840);
        self.io.set(FIFOLR, fifo);
        self.io.set(SAR, terminal.end);
        self.io.set(CTL_H, terminal.words - word_adjustment);
        self.io.set(RAW_BLOCK, BIT);
        self.io.set(RAW_TFR, BIT);
        unsafe { Storage::interrupt_at(self.producer.storage, BASE, || 0) }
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
    assert!(unsafe { f.producer.halt() });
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
        assert_eq!(unsafe { f.producer.halt() }, adjustment == 0);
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
    assert!(unsafe { f.producer.halt() });
    assert!(f.producer.guards_ok());
}
