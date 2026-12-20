extern crate std;

use super::{controller::*, *};
use core::cell::{Cell, RefCell};
use std::{boxed::Box, collections::BTreeMap, vec::Vec};

const FIRST: u32 = 0x0300_4000;
const SECOND: u32 = FIRST + size_of::<Block>() as u32;

struct Model {
    registers: BTreeMap<u32, u32>,
    writes: Vec<(u32, u32)>,
    may_clear: bool,
    may_issue_clear: bool,
    may_clear_underrun: bool,
    may_clear_dma_error: bool,
    may_disable: bool,
    may_disable_request: bool,
    may_suspend: bool,
    may_start_tx: bool,
    may_stop_tx: bool,
    may_restore_dma: bool,
}

impl Model {
    fn new() -> Self {
        Self {
            registers: BTreeMap::from([(TXCR, 0x401f), (CKR, 0x0003_3f3f), (DMACR, 0x001f_0007)]),
            writes: Vec::new(),
            may_clear: true,
            may_issue_clear: true,
            may_clear_underrun: true,
            may_clear_dma_error: true,
            may_disable: true,
            may_disable_request: true,
            may_suspend: true,
            may_start_tx: true,
            may_stop_tx: true,
            may_restore_dma: true,
        }
    }

    fn get(&self, register: u32) -> u32 {
        *self.registers.get(&register).unwrap_or(&0)
    }

    fn set(&mut self, register: u32, value: u32) {
        self.registers.insert(register, value);
    }

    fn complete_block(&mut self) {
        assert_eq!(self.get(CH_EN), BIT);
        self.set(CH_EN, 0);
        self.set(RAW_TFR, BIT);
        self.set(FIFOLR, 16);
    }

    fn drain_prefill(&mut self) {
        assert_eq!(self.get(CH_EN), BIT);
        assert_eq!(self.get(CFG) & SUSPEND, SUSPEND);
        assert_eq!(self.get(DMACR) & REQUEST, REQUEST);
        assert_eq!(self.get(XFER), 1);
        self.set(CFG, self.get(CFG) | FIFO_EMPTY);
    }

    fn submissions(&self) -> Vec<u32> {
        self.writes
            .iter()
            .filter_map(|&(register, value)| (register == SAR).then_some(value))
            .collect()
    }
}

struct Port<'a>(&'a RefCell<Model>);

impl Registers for Port<'_> {
    fn read(&mut self, register: u32) -> u32 {
        self.0.borrow().get(register)
    }

    fn write(&mut self, register: u32, value: u32) {
        let mut hw = self.0.borrow_mut();
        hw.writes.push((register, value));
        match register {
            CH_EN => {
                assert_eq!(value & 0xff00, WE);
                if value & BIT != 0 {
                    assert_eq!(hw.get(DMA_CFG), 1);
                    assert_eq!(hw.get(CH_EN), 0);
                    assert_eq!(hw.get(RAW_TFR) & BIT, 0);
                    assert_eq!(hw.get(RAW_ERR) & BIT, 0);
                    hw.set(CH_EN, BIT);
                } else {
                    assert_eq!(hw.get(CFG) & (SUSPEND | FIFO_EMPTY), SUSPEND | FIFO_EMPTY);
                    if hw.may_disable {
                        hw.set(CH_EN, 0);
                    }
                }
            }
            CFG => {
                let empty = hw.get(CFG) & FIFO_EMPTY;
                let value = if hw.may_suspend {
                    value
                } else {
                    value & !SUSPEND
                };
                hw.set(CFG, value | empty);
            }
            XFER if value == 1 && !hw.may_start_tx => {}
            XFER if value == 0 && !hw.may_stop_tx => {}
            DMACR if value & REQUEST == 0 && !hw.may_disable_request => {}
            CLEAR_TFR => {
                let preserved = hw.get(RAW_TFR) & !value;
                hw.set(RAW_TFR, preserved);
            }
            r if r == CLEAR_TFR + 4 * 8 && hw.may_clear_dma_error => {
                let preserved = hw.get(RAW_ERR) & !value;
                hw.set(RAW_ERR, preserved);
            }
            DMA_CFG if value == 0 && !hw.may_restore_dma => {}
            CLR => {
                assert_eq!(hw.get(CH_EN), 0);
                assert_eq!(hw.get(XFER), 0);
                assert_eq!(hw.get(DMACR) & REQUEST, 0);
                if hw.may_issue_clear {
                    if hw.may_clear {
                        hw.set(FIFOLR, 0);
                        hw.set(CLR, 0);
                    } else {
                        hw.set(CLR, value);
                    }
                }
            }
            INTCR => {
                if value & 4 != 0 && hw.may_clear_underrun {
                    hw.set(INTSR, 0);
                }
                hw.set(INTCR, value & !4);
            }
            TXDR => {
                assert_eq!(value, 0);
                assert_eq!(hw.get(CH_EN), 0);
                assert_eq!(hw.get(DMACR) & REQUEST, 0);
                assert_eq!(hw.get(XFER), 1);
                let words = hw.get(FIFOLR);
                assert!(words < 32);
                hw.set(FIFOLR, words + 1);
            }
            _ => hw.set(register, value),
        }
    }
}

#[test]
fn early_stop_without_dma_backpressure_never_starts_tx() {
    for submitted in [false, true] {
        let hw = RefCell::new(Model::new());
        let mut port = Port(&hw);
        let clock = Cell::new(0);
        let mut playback = attach(&mut port, &clock, Rate::Hz88200);
        assert!(playback.start());
        assert_eq!(playback.enqueue_pcm24(&[[1, 2]]), 1);
        if submitted {
            assert_eq!(playback.service(), Ok(Progress::Submitted));
            let mut hw = hw.borrow_mut();
            let config = hw.get(CFG);
            hw.set(CFG, config | FIFO_EMPTY);
        }
        assert_eq!(playback.abort(), Ok(true));
        assert_eq!(playback.state(), State::Stopped);
        assert!(!hw.borrow().writes.contains(&(XFER, 1)));
        if !submitted {
            assert!(hw.borrow().writes.is_empty());
        }
    }
}

#[test]
fn stop_during_prefill_waits_for_delayed_muted_drain() {
    let hw = RefCell::new(Model::new());
    let mut port = Port(&hw);
    let clock = Cell::new(0);
    let mut playback = attach(&mut port, &clock, Rate::Hz96000);
    assert!(playback.start());
    assert_eq!(playback.enqueue_pcm24(&[[1, 2]]), 1);
    assert_eq!(playback.enqueue_pcm24(&[[3, 4]]), 1);
    assert_eq!(playback.service(), Ok(Progress::Submitted));
    hw.borrow_mut().set(FIFOLR, 17);

    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.state(), State::Aborting);
    {
        let hw = hw.borrow();
        assert_eq!(hw.get(CH_EN), BIT);
        assert_eq!(hw.get(XFER), 1);
        assert_eq!(hw.writes.last(), Some(&(XFER, 1)));
        assert_eq!(hw.writes[hw.writes.len() - 2], (CFG, 0x0840 | SUSPEND));
    }
    clock.set(350);
    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.service(), Ok(Progress::Idle));
    assert_eq!(playback.refill_slots(|_| panic!("stop closes queue")), 0);
    assert!(playback.active.is_some());
    assert_eq!(hw.borrow().submissions(), [FIRST]);
    hw.borrow_mut().drain_prefill();
    assert_eq!(playback.abort(), Ok(true));
    assert_eq!(playback.state(), State::Stopped);
    assert_eq!(playback.counters(), Counters::default());
    assert_eq!(hw.borrow().get(XFER), 0);
    assert_eq!(hw.borrow().get(DMACR) & REQUEST, 0);
    assert_eq!(hw.borrow().get(FIFOLR), 0);
    assert_eq!(hw.borrow().get(CH_EN), 0);
    assert!(playback.start());
    assert_eq!(playback.service(), Ok(Progress::Pending));
    assert_eq!(hw.borrow().submissions(), [FIRST]);
}

#[test]
fn failed_prefill_drain_retains_source_and_can_retry() {
    let hw = RefCell::new(Model::new());
    let mut port = Port(&hw);
    let clock = Cell::new(0);
    let mut playback = attach(&mut port, &clock, Rate::Hz96000);
    assert!(playback.start());
    assert_eq!(playback.enqueue_pcm24(&[[1, 2]]), 1);
    assert_eq!(playback.service(), Ok(Progress::Submitted));
    {
        let mut hw = hw.borrow_mut();
        hw.set(FIFOLR, 17);
        hw.may_suspend = false;
    }
    assert_eq!(playback.abort(), Ok(false));
    assert!(!hw.borrow().writes.contains(&(XFER, 1)));
    {
        let mut hw = hw.borrow_mut();
        hw.may_suspend = true;
        let dmacr = hw.get(DMACR);
        hw.set(DMACR, dmacr & !REQUEST);
    }
    assert_eq!(playback.abort(), Ok(false));
    assert!(!hw.borrow().writes.contains(&(XFER, 1)));
    {
        let mut hw = hw.borrow_mut();
        let dmacr = hw.get(DMACR);
        hw.set(DMACR, dmacr | REQUEST);
        hw.may_start_tx = false;
    }
    assert_eq!(playback.abort(), Ok(false));
    assert!(hw.borrow().writes.contains(&(XFER, 1)));
    clock.set(CLEANUP_US);
    assert_eq!(playback.abort(), Err(Error::Halt));
    assert_eq!(playback.state(), State::Fault);
    assert!(playback.active.is_some());
    assert!(!playback.start());
    assert_eq!(
        playback.refill_slots(|_| panic!("source is still reserved")),
        0
    );
    {
        let mut hw = hw.borrow_mut();
        assert_eq!(hw.get(CH_EN), BIT);
        assert_eq!(hw.get(XFER), 0);
        assert_eq!(hw.get(DMACR) & REQUEST, REQUEST);
        assert!(!hw.writes.contains(&(CLR, 1)));
        hw.may_start_tx = true;
    }
    assert_eq!(playback.abort(), Ok(false));
    clock.set(2 * CLEANUP_US);
    assert_eq!(playback.abort(), Err(Error::Halt));
    assert_eq!(hw.borrow().get(CH_EN), BIT);
    assert_eq!(hw.borrow().get(XFER), 1);
    assert!(playback.active.is_some());
    hw.borrow_mut().drain_prefill();
    assert_eq!(playback.abort(), Ok(true));
}

#[test]
fn prefill_fault_and_drop_do_not_start_serializer() {
    let hw = RefCell::new(Model::new());
    let mut port = Port(&hw);
    let clock = Cell::new(0);
    let mut playback = attach(&mut port, &clock, Rate::Hz96000);
    assert!(playback.start());
    assert_eq!(playback.enqueue_pcm24(&[[1, 2]]), 1);
    assert_eq!(playback.service(), Ok(Progress::Submitted));
    hw.borrow_mut().set(RAW_ERR, BIT);
    assert_eq!(playback.service(), Err(Error::Dma));
    assert!(playback.active.is_some());
    drop(playback);
    let hw = hw.borrow();
    assert!(!hw.writes.contains(&(XFER, 1)));
    assert_eq!(hw.get(CH_EN), BIT);
}

fn attach<'a, 'hw>(
    port: &'a mut Port<'hw>,
    clock: &'a Cell<u32>,
    rate: Rate,
) -> Playback<'a, Port<'hw>, impl FnMut() -> u32 + 'a> {
    let [a, b] = Box::leak(Box::new([[[0; 2]; BLOCK_FRAMES]; 2]));
    Playback::attach_at(port, || clock.get(), rate, [a, b], [FIRST, SECOND]).unwrap()
}

#[test]
fn isolated_abort_after_underflow_gives_silence_time_to_complete_without_suspend() {
    for rate in [Rate::Hz88200, Rate::Hz96000] {
        for explicit_silence in [false, true] {
            let hw = RefCell::new(Model::new());
            let mut port = Port(&hw);
            let start = u32::MAX - 100;
            let clock = Cell::new(start);
            let mut playback = attach(&mut port, &clock, rate);
            playback.start();
            playback.enqueue_pcm24(&[[1, 2]]);
            assert_eq!(playback.service_latched(), Ok(Progress::Submitted));
            hw.borrow_mut().set(FIFOLR, 16);
            assert_eq!(playback.service_latched(), Ok(Progress::Pending));
            if explicit_silence {
                assert_eq!(playback.enqueue_silence(), BLOCK_FRAMES);
            }
            hw.borrow_mut().complete_block();
            let progress = if explicit_silence {
                Progress::Submitted
            } else {
                Progress::Underflow
            };
            assert_eq!(playback.service_latched(), Ok(progress));
            playback.enqueue_pcm24(&[[3, 4]]);
            let writes = hw.borrow().writes.len();
            assert_eq!(playback.abort(), Ok(false));
            assert_eq!(playback.halt_detail(), 1);
            assert_eq!(playback.service_latched(), Ok(Progress::Idle));
            assert_eq!(playback.refill_slots(|_| panic!("abort closes queue")), 0);
            clock.set(start.wrapping_add(rate.block_us()));
            assert_eq!(playback.abort(), Ok(false));
            assert_eq!(hw.borrow().writes.len(), writes);
            assert_eq!(hw.borrow().get(CH_EN), BIT);
            // Natural completion proves the last write without needing the
            // channel FIFO status on a disabled channel.
            hw.borrow_mut().complete_block();
            hw.borrow_mut().set(INTSR, 2);
            assert_eq!(playback.abort(), Ok(true));
            assert_eq!(playback.halt_detail(), 0);
            assert_eq!(playback.counters().frames, 1);
            assert_eq!(hw.borrow().submissions(), [FIRST, SECOND]);
            assert_eq!(hw.borrow().get(INTSR), 0);
            assert_eq!(hw.borrow().get(XFER), 0);
            assert_eq!(hw.borrow().get(DMA_CFG), 0);
        }
    }
}

#[test]
fn silent_abort_drains_with_suspend_after_natural_deadline_then_quarantines() {
    let hw = RefCell::new(Model::new());
    let mut port = Port(&hw);
    let clock = Cell::new(0);
    let rate = Rate::Hz96000;
    let mut playback = attach(&mut port, &clock, rate);
    playback.start();
    playback.enqueue_silence();
    assert_eq!(playback.service_latched(), Ok(Progress::Submitted));
    hw.borrow_mut().set(FIFOLR, 16);
    assert_eq!(playback.service_latched(), Ok(Progress::Pending));
    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.halt_detail(), 1);
    clock.set(rate.block_us() + CLEANUP_US);
    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.halt_detail(), 3);
    assert_eq!(hw.borrow().get(CFG) & SUSPEND, SUSPEND);
    clock.set(rate.block_us() + 2 * CLEANUP_US);
    assert_eq!(playback.abort(), Err(Error::Halt));
    assert_eq!(playback.halt_detail(), 3);
    assert_eq!(hw.borrow().get(XFER), 1);
    assert_eq!(hw.borrow().get(DMACR) & REQUEST, REQUEST);
    assert_eq!(hw.borrow().get(CH_EN), BIT);
    assert!(playback.active.is_some());
    assert!(!playback.start());
    hw.borrow_mut().drain_prefill();
    assert_eq!(playback.abort(), Ok(true));
    assert_eq!(playback.halt_detail(), 0);
}

#[test]
fn abort_retries_unacknowledged_writes_and_exposes_the_blocked_gate() {
    let hw = RefCell::new(Model::new());
    let mut port = Port(&hw);
    let clock = Cell::new(0);
    let mut playback = attach(&mut port, &clock, Rate::Hz96000);
    playback.start();
    playback.enqueue_pcm24(&[[1, 2]]);
    assert_eq!(playback.service_latched(), Ok(Progress::Submitted));
    {
        let mut hw = hw.borrow_mut();
        hw.set(FIFOLR, 16);
        let cfg = hw.get(CFG);
        hw.set(CFG, cfg | FIFO_EMPTY);
        hw.may_suspend = false;
        hw.may_disable = false;
        hw.may_disable_request = false;
        hw.may_stop_tx = false;
        hw.may_issue_clear = false;
        hw.may_clear_underrun = false;
        hw.may_clear_dma_error = false;
        hw.may_restore_dma = false;
    }
    assert_eq!(playback.service_latched(), Ok(Progress::Pending));
    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.halt_detail(), 2);
    hw.borrow_mut().may_suspend = true;
    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.halt_detail(), 4);
    hw.borrow_mut().may_disable = true;
    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.halt_detail(), 5);
    assert_eq!(hw.borrow().get(XFER), 1);
    hw.borrow_mut().may_disable_request = true;
    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.halt_detail(), 6);
    hw.borrow_mut().may_stop_tx = true;
    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.halt_detail(), 8);
    assert_eq!(hw.borrow().get(CLR), 0);
    {
        let mut hw = hw.borrow_mut();
        hw.may_issue_clear = true;
        hw.may_clear = false;
    }
    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.halt_detail(), 7);
    {
        let mut hw = hw.borrow_mut();
        hw.set(CLR, 0);
        hw.set(FIFOLR, 0);
        hw.set(INTSR, 2);
        hw.set(RAW_ERR, BIT | 1);
    }
    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.halt_detail(), 9);
    hw.borrow_mut().may_clear_underrun = true;
    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.halt_detail(), 10);
    hw.borrow_mut().may_clear_dma_error = true;
    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.halt_detail(), 11);
    assert_eq!(hw.borrow().get(RAW_ERR), 1);
    hw.borrow_mut().may_restore_dma = true;
    assert_eq!(playback.abort(), Ok(true));
    assert_eq!(playback.halt_detail(), 0);
}

#[test]
fn refuses_bad_storage_busy_hardware_and_clock_gated_mmio() {
    let hw = RefCell::new(Model::new());
    let mut port = Port(&hw);
    for (addresses, error) in [
        ([FIRST, FIRST], Error::Memory),
        ([FIRST + 1, SECOND], Error::Memory),
        ([FIRST, 0x0305_0000], Error::Memory),
        (
            [FIRST, 0x0305_0000 - size_of::<Block>() as u32 + 4],
            Error::Memory,
        ),
        ([FIRST, SECOND], Error::Busy),
    ] {
        hw.borrow_mut().set(CH_EN, 1);
        let [a, b] = Box::leak(Box::new([[[0; 2]; BLOCK_FRAMES]; 2]));
        assert!(matches!(
            Playback::attach_at(&mut port, || 0, Rate::Hz96000, [a, b], addresses),
            Err(actual) if actual == error
        ));
    }
    hw.borrow_mut().set(CLKGATE7, 1 << 13);
    let [a, b] = Box::leak(Box::new([[[0; 2]; BLOCK_FRAMES]; 2]));
    assert!(matches!(
        Playback::attach_at(&mut port, || 0, Rate::Hz96000, [a, b], [FIRST, SECOND]),
        Err(Error::Configuration)
    ));
    assert!(hw.borrow().writes.is_empty());
}

#[test]
fn programs_stock_direct_path_and_hands_off_in_order() {
    let hw = RefCell::new(Model::new());
    let mut port = Port(&hw);
    let time = Cell::new(0);
    let mut playback = attach(&mut port, &time, Rate::Hz96000);

    assert!(playback.start());
    assert_eq!(playback.service(), Ok(Progress::Pending));
    assert_eq!(
        playback.enqueue_pcm24(&[[-0x80_0000, 0x7f_ffff], [-1, 1]]),
        2
    );
    assert_eq!(playback.enqueue_pcm16(&[[-32768, 32767]]), 1);
    assert_eq!(
        playback.refill_slots(|_| panic!("both blocks are occupied")),
        0
    );
    assert_eq!(
        playback.blocks[0][..2],
        [[0x8000_0000, 0x7fff_ff00], [0xffff_ff00, 0x100]]
    );
    assert_eq!(playback.blocks[1][0], [0x8000_0000, 0x7fff_0000]);
    assert!(playback.blocks[0][2..].iter().all(|&frame| frame == [0, 0]));

    hw.borrow_mut().set(RAW_TFR, BIT | 1);
    assert_eq!(playback.service(), Ok(Progress::Submitted));
    {
        let hw = hw.borrow();
        assert_eq!(hw.submissions(), [FIRST]);
        assert_eq!(hw.get(DAR), 0x4003_0024);
        assert_eq!(hw.get(LLP), 0);
        assert_eq!(hw.get(CTL), 0x0090_9125);
        assert_eq!(hw.get(CTL_H), 960);
        assert_eq!(hw.get(CFG), 0x0840);
        assert_eq!(hw.get(CFG_H), 0x1007);
        assert_eq!(hw.get(DMACR), 0x001f_0110);
        assert_eq!(hw.get(RAW_TFR), 1);
        assert_eq!(hw.get(XFER), 0);
        assert!((0..5).all(|event| hw.get(MASK_TFR + event * 8) == WE));
    }
    hw.borrow_mut().set(FIFOLR, 16);
    assert_eq!(playback.service(), Ok(Progress::Pending));
    assert_eq!(hw.borrow().get(XFER), 1);
    hw.borrow_mut().set(RAW_TFR, BIT | 1);
    assert_eq!(playback.service(), Ok(Progress::Pending));
    assert_eq!(
        playback.refill_slots(|_| panic!("DMA still owns the first block")),
        0
    );

    hw.borrow_mut().complete_block();
    assert_eq!(playback.service(), Ok(Progress::Submitted));
    assert_eq!(playback.counters().frames, 2);
    assert_eq!(hw.borrow().submissions(), [FIRST, SECOND]);
    assert_eq!(playback.enqueue_pcm24(&[[-5, 7]]), 1);
    hw.borrow_mut().complete_block();
    assert_eq!(playback.service(), Ok(Progress::Submitted));
    assert_eq!(playback.counters().frames, 3);
    assert_eq!(hw.borrow().submissions(), [FIRST, SECOND, FIRST]);
    hw.borrow_mut().complete_block();
    assert_eq!(playback.service(), Ok(Progress::Underflow));
    assert!(playback.blocks[1].iter().all(|&frame| frame == [0, 0]));
    assert_eq!(
        playback.counters(),
        Counters {
            frames: 4,
            underflows: 1
        }
    );
}

#[test]
fn eof_drains_a_silent_guard_and_reuses_buffers_after_fifo_clear() {
    let hw = RefCell::new(Model::new());
    let mut port = Port(&hw);
    let time = Cell::new(0);
    let mut playback = attach(&mut port, &time, Rate::Hz88200);
    assert!(playback.start());
    assert_eq!(
        playback.refill_slots(|block| {
            block.fill([0x789a_bc00, 0x1234_5600]);
            block.len()
        }),
        BLOCK_FRAMES
    );
    playback.finish();
    assert_eq!(playback.refill_slots(|_| panic!("EOF closes queue")), 0);
    assert_eq!(playback.service(), Ok(Progress::Submitted));
    hw.borrow_mut().set(FIFOLR, 16);
    assert_eq!(playback.service(), Ok(Progress::Pending));
    hw.borrow_mut().complete_block();
    assert_eq!(playback.service(), Ok(Progress::Submitted));
    assert!(playback.blocks[1].iter().all(|&frame| frame == [0, 0]));
    hw.borrow_mut().complete_block();
    assert_eq!(playback.service(), Ok(Progress::Pending));
    assert_eq!(playback.state(), State::Draining);
    assert_eq!(playback.service(), Ok(Progress::Pending));
    assert_eq!(hw.borrow().get(XFER), 1);

    hw.borrow_mut().set(FIFOLR, 0);
    hw.borrow_mut().set(INTSR, 2);
    assert_eq!(playback.service(), Ok(Progress::Idle));
    assert_eq!(playback.state(), State::Stopped);
    assert_eq!(
        playback.counters(),
        Counters {
            frames: BLOCK_FRAMES as u64,
            underflows: 0
        }
    );
    assert_eq!(hw.borrow().get(XFER), 0);
    assert_eq!(hw.borrow().get(INTSR), 0);
    assert_eq!(hw.borrow().get(DMACR), 0x001f_0007);
    assert_eq!(hw.borrow().get(DMA_CFG), 0);
    assert!(playback.start());
    assert_eq!(playback.counters(), Counters::default());
    assert_eq!(playback.service(), Ok(Progress::Pending));
    assert!(playback.abort().unwrap());
}

#[test]
fn fault_and_stop_quarantine_the_buffer_until_suspend_disable_and_clear() {
    let hw = RefCell::new(Model::new());
    let mut port = Port(&hw);
    let clock = Cell::new(u32::MAX - 100);
    let mut playback = attach(&mut port, &clock, Rate::Hz48000);
    playback.start();
    assert_eq!(playback.enqueue_pcm16(&[[1, -1]]), 1);
    assert_eq!(playback.service(), Ok(Progress::Submitted));
    hw.borrow_mut().set(FIFOLR, 16);
    assert_eq!(playback.service(), Ok(Progress::Pending));

    hw.borrow_mut().set(RAW_ERR, BIT);
    assert_eq!(playback.service(), Err(Error::Dma));
    assert_eq!(playback.state(), State::Fault);
    assert_eq!(hw.borrow().get(CFG) & SUSPEND, SUSPEND);
    assert_eq!(hw.borrow().get(CH_EN), BIT);
    assert_eq!(hw.borrow().get(XFER), 1);
    assert!(playback.active.is_some());
    assert!(!playback.start());
    assert_eq!(playback.refill_slots(|_| panic!("fault is latched")), 0);

    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(playback.service(), Ok(Progress::Idle));
    clock.set(2_100);
    assert_eq!(playback.abort(), Err(Error::Halt));
    {
        let mut hw = hw.borrow_mut();
        hw.set(CFG, SUSPEND | FIFO_EMPTY);
        hw.may_disable = false;
        hw.may_clear = false;
    }
    assert_eq!(playback.abort(), Ok(false));
    assert!(playback.active.is_some());
    hw.borrow_mut().may_disable = true;
    assert_eq!(playback.abort(), Ok(false));
    assert_eq!(hw.borrow().get(CH_EN), 0);
    assert_eq!(hw.borrow().get(CLR), 1);
    assert_eq!(playback.state(), State::Aborting);
    {
        let mut hw = hw.borrow_mut();
        hw.set(CLR, 0);
        hw.set(FIFOLR, 0);
    }
    assert_eq!(playback.abort(), Ok(true));
    assert_eq!(playback.counters().frames, 0);
    assert!(playback.start());
    assert_eq!(playback.service(), Ok(Progress::Pending));
    assert_eq!(hw.borrow().submissions(), [FIRST]);
}

#[test]
fn preload_timeout_and_serializer_underrun_latch_faults() {
    for (status, expected) in [(0, Error::Deadline), (2, Error::Underrun)] {
        let hw = RefCell::new(Model::new());
        let mut port = Port(&hw);
        let clock = Cell::new(0);
        let mut playback = attach(&mut port, &clock, Rate::Hz96000);
        playback.start();
        playback.enqueue_pcm24(&[[1, 2]]);
        assert_eq!(playback.service(), Ok(Progress::Submitted));
        if status != 0 {
            hw.borrow_mut().set(FIFOLR, 16);
            assert_eq!(playback.service(), Ok(Progress::Pending));
            hw.borrow_mut().set(INTSR, status);
        } else {
            clock.set(CLEANUP_US);
        }
        assert_eq!(playback.service(), Err(expected));
        assert_eq!(playback.state(), State::Fault);
    }
}

#[test]
fn native_fault_latches_before_any_transport_cleanup() {
    for rate in [Rate::Hz88200, Rate::Hz96000] {
        for error in [Error::Dma, Error::Underrun, Error::Deadline] {
            let hw = RefCell::new(Model::new());
            let mut port = Port(&hw);
            let clock = Cell::new(0);
            let mut playback = attach(&mut port, &clock, rate);
            playback.start();
            playback.enqueue_pcm24(&[[1, 2]]);
            assert_eq!(playback.service_latched(), Ok(Progress::Submitted));
            hw.borrow_mut().set(FIFOLR, 16);
            assert_eq!(playback.service_latched(), Ok(Progress::Pending));
            match error {
                Error::Dma => hw.borrow_mut().set(RAW_ERR, BIT),
                Error::Underrun => hw.borrow_mut().set(INTSR, 2),
                Error::Deadline => clock.set(rate.block_us() + CLEANUP_US),
                _ => unreachable!(),
            }
            let writes = hw.borrow().writes.len();
            assert_eq!(playback.service_latched(), Err(error));
            assert_eq!(playback.state(), State::Fault);
            assert_eq!(playback.service_latched(), Ok(Progress::Idle));
            assert_eq!(playback.refill_slots(|_| panic!("latched")), 0);
            drop(playback);
            let hw = hw.borrow();
            assert_eq!(hw.writes.len(), writes);
            assert_eq!(hw.get(XFER), 1);
            assert_eq!(hw.get(CH_EN), BIT);
        }
    }
}

#[test]
fn native_fault_feeds_zeros_only_after_verified_dma_retirement() {
    let hw = RefCell::new(Model::new());
    let mut port = Port(&hw);
    let clock = Cell::new(0);
    let mut playback = attach(&mut port, &clock, Rate::Hz96000);
    playback.start();
    playback.enqueue_pcm24(&[[1, 2]]);
    assert_eq!(playback.service_latched(), Ok(Progress::Submitted));
    hw.borrow_mut().set(FIFOLR, 16);
    assert_eq!(playback.service_latched(), Ok(Progress::Pending));
    hw.borrow_mut().set(INTSR, 2);
    assert_eq!(playback.service_latched(), Err(Error::Underrun));
    assert!(!playback.service_fault_silence());
    hw.borrow_mut().drain_prefill();
    hw.borrow_mut().may_disable = false;
    assert!(!playback.service_fault_silence());
    assert_eq!(hw.borrow().get(FIFOLR), 16);
    assert_eq!(hw.borrow().get(INTSR), 2);

    {
        let mut hw = hw.borrow_mut();
        hw.may_disable = true;
        hw.may_disable_request = false;
    }
    assert!(!playback.service_fault_silence());
    assert_eq!(hw.borrow().get(CH_EN), 0);
    assert_eq!(hw.borrow().get(FIFOLR), 16);

    hw.borrow_mut().may_disable_request = true;
    assert!(playback.service_fault_silence());
    assert_eq!(hw.borrow().get(FIFOLR), 32);
    assert_eq!(hw.borrow().get(INTSR), 0);
    assert_eq!(hw.borrow().get(XFER), 1);
    hw.borrow_mut().set(FIFOLR, 0);
    hw.borrow_mut().set(INTSR, 2);
    assert!(!playback.service_fault_silence());
    assert_eq!(hw.borrow().get(FIFOLR), 32);
    assert_eq!(hw.borrow().get(INTSR), 2);
    assert!(!hw.borrow().writes.contains(&(XFER, 0)));
    assert_eq!(playback.abort(), Ok(true));
    assert_eq!(hw.borrow().get(XFER), 0);
}

#[test]
fn native_fault_during_prefill_never_starts_tx_for_silence() {
    let hw = RefCell::new(Model::new());
    let mut port = Port(&hw);
    let clock = Cell::new(0);
    let mut playback = attach(&mut port, &clock, Rate::Hz88200);
    playback.start();
    playback.enqueue_pcm24(&[[1, 2]]);
    assert_eq!(playback.service_latched(), Ok(Progress::Submitted));
    hw.borrow_mut().set(RAW_ERR, BIT);
    assert_eq!(playback.service_latched(), Err(Error::Dma));
    assert!(!playback.service_fault_silence());
    assert!(!hw.borrow().writes.contains(&(XFER, 1)));
}

#[test]
#[ignore = "requires libFLAC CLI and local target/hires recordings"]
fn real_24_bit_slot_handoff() {
    use std::{path::Path, process::Command};

    const FRAMES: usize = BLOCK_FRAMES * 20 + 17;
    for rate in [Rate::Hz88200, Rate::Hz96000] {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let source = root.join(std::format!("target/hires/{}.flac", rate.hz()));
        let raw = Command::new("flac")
            .args([
                "-dcs",
                "--force-raw-format",
                "--endian=big",
                "--sign=signed",
            ])
            .arg(std::format!("--until={FRAMES}"))
            .arg(source)
            .output()
            .unwrap();
        assert!(raw.status.success(), "{:?}", raw.stderr);
        assert_eq!(raw.stdout.len(), FRAMES * 6);
        assert!(raw.stdout.chunks_exact(3).any(|word| word[2] != 0));
        assert!(
            raw.stdout
                .chunks_exact(6)
                .any(|frame| frame[..3] != frame[3..])
        );

        let hw = RefCell::new(Model::new());
        let mut port = Port(&hw);
        let clock = Cell::new(0);
        let mut playback = attach(&mut port, &clock, rate);
        playback.start();
        for (index, block) in raw.stdout.chunks(BLOCK_FRAMES * 6).enumerate() {
            let pcm: Vec<_> = block
                .chunks_exact(6)
                .map(|frame| {
                    [0, 3]
                        .map(|i| i32::from_be_bytes([frame[i], frame[i + 1], frame[i + 2], 0]) >> 8)
                })
                .collect();
            assert_eq!(playback.enqueue_pcm24(&pcm), pcm.len());
            if index > 0 {
                hw.borrow_mut().complete_block();
            }
            assert_eq!(playback.service(), Ok(Progress::Submitted));
            let buffer = &playback.blocks[index % 2];
            for (frame, slots) in block.chunks_exact(6).zip(buffer.iter()) {
                let [left, right] = slots.map(u32::to_be_bytes);
                assert_eq!(left, [frame[0], frame[1], frame[2], 0]);
                assert_eq!(right, [frame[3], frame[4], frame[5], 0]);
            }
            assert!(buffer[pcm.len()..].iter().all(|slots| *slots == [0, 0]));
            if index == 0 {
                hw.borrow_mut().set(FIFOLR, 16);
                assert_eq!(playback.service(), Ok(Progress::Pending));
            }
        }
        playback.finish();
        hw.borrow_mut().complete_block();
        assert_eq!(playback.service(), Ok(Progress::Submitted));
        hw.borrow_mut().complete_block();
        assert_eq!(playback.service(), Ok(Progress::Pending));
        hw.borrow_mut().set(FIFOLR, 0);
        assert_eq!(playback.service(), Ok(Progress::Idle));
        assert_eq!(
            playback.counters(),
            Counters {
                frames: FRAMES as u64,
                underflows: 0
            }
        );
    }
}
