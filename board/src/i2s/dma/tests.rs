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
    reject_write: Option<u32>,
    update_on_read: Option<(u32, u32, u32)>,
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
            reject_write: None,
            update_on_read: None,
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
        let mut hw = self.0.borrow_mut();
        let value = hw.get(register);
        if let Some((trigger, address, next)) = hw.update_on_read
            && register == trigger
        {
            hw.update_on_read = None;
            hw.set(address, next);
        }
        value
    }

    fn write(&mut self, register: u32, value: u32) {
        let mut hw = self.0.borrow_mut();
        hw.writes.push((register, value));
        if hw.reject_write == Some(register) {
            return;
        }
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
            r if (CLEAR_TFR + 8..=CLEAR_TFR + 4 * 8).contains(&r) => {
                assert_eq!(value, BIT);
                let raw = RAW_TFR + (r - CLEAR_TFR);
                if raw != RAW_ERR || hw.may_clear_dma_error {
                    let preserved = hw.get(raw) & !value;
                    hw.set(raw, preserved);
                }
            }
            r if (MASK_TFR..=MASK_TFR + 4 * 8).contains(&r) => {
                assert_eq!(value, WE);
                let preserved = hw.get(r) & !BIT;
                hw.set(r, preserved);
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
        assert!((0..5).all(|event| hw.writes.contains(&(MASK_TFR + event * 8, WE))));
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

mod linked {
    use super::*;
    use crate::i2s::dma::chain::{Chain, Event, Storage};

    const DESCRIPTORS: u32 = FIRST + (3 * size_of::<Block>()) as u32;
    const OTHER: u32 = BIT >> 1;
    const TERMINAL: [(u32, u32); 4] = [
        (RAW_TFR, BIT | OTHER),
        (CH_EN, 0),
        (LLP, 0),
        (CFG, 0x0840 | FIFO_EMPTY),
    ];

    fn attach<'a, 'hw>(
        io: &'a mut Port<'hw>,
        clock: &'a Cell<u32>,
    ) -> Chain<'a, Port<'hw>, impl FnMut() -> u32 + 'a, 3> {
        Chain::attach_model(
            io,
            move || clock.get(),
            Rate::Hz96000,
            Box::leak(Box::new(Storage::new())),
            FIRST,
        )
        .unwrap()
    }

    #[test]
    fn validates_entire_aligned_arena_before_touching_mmio() {
        struct NoMmio;
        impl Registers for NoMmio {
            fn read(&mut self, _: u32) -> u32 {
                panic!("invalid arenas must be rejected before MMIO");
            }
            fn write(&mut self, _: u32, _: u32) {
                panic!("invalid arenas must be rejected before MMIO");
            }
        }
        let end = crate::memory::SYSRAM0.end;
        for address in [FIRST + 1, 0, end - 4, u32::MAX - 3] {
            assert!(matches!(
                Chain::attach_model(
                    &mut NoMmio,
                    || 0,
                    Rate::Hz96000,
                    Box::leak(Box::new(Storage::<3>::new())),
                    address,
                ),
                Err(Error::Memory)
            ));
        }
        assert!(matches!(
            Chain::attach_model(
                &mut NoMmio,
                || 0,
                Rate::Hz96000,
                Box::leak(Box::new(Storage::<1>::new())),
                FIRST,
            ),
            Err(Error::Memory)
        ));
        assert_eq!(align_of::<Storage<3>>(), 4);
        assert_eq!(size_of::<Storage<3>>(), 3 * (size_of::<Block>() + 24));
    }

    #[test]
    fn publishes_exact_forward_descriptors_and_one_silent_tail() {
        let hw = RefCell::new(Model::new());
        let mut io = Port(&hw);
        let clock = Cell::new(u32::MAX - 10);
        let mut chain = attach(&mut io, &clock);
        assert_eq!(chain.submit(), Err(Error::Configuration));
        assert_eq!(
            chain.refill_slots(|_| BLOCK_FRAMES + 1),
            Err(Error::Configuration)
        );
        assert_eq!(
            chain.refill_slots(|block| {
                block.fill([99, 99]);
                0
            }),
            Ok(0)
        );
        assert_eq!(
            chain.refill_slots(|block| {
                block[0] = [1, 2];
                1
            }),
            Ok(1)
        );
        assert_eq!(
            chain.refill_slots(|block| {
                block[0] = [3, 4];
                2
            }),
            Ok(2)
        );
        assert_eq!(
            chain.refill_slots(|_| panic!("no spare audio entry")),
            Err(Error::Busy)
        );
        for event in 0..5 {
            hw.borrow_mut().set(RAW_TFR + event * 8, BIT | OTHER);
            hw.borrow_mut().set(MASK_TFR + event * 8, OTHER);
        }

        let mut descriptors = Vec::new();
        chain
            .submit_model(|address, descriptor, frames| {
                assert!(hw.borrow().writes.is_empty());
                descriptors.push((address, descriptor, frames.to_vec()));
            })
            .unwrap();
        assert_eq!(descriptors.len(), 3);
        for (index, (address, descriptor, frames)) in descriptors.iter().enumerate() {
            assert_eq!(*address, DESCRIPTORS + index as u32 * 24);
            assert_eq!(descriptor[0], FIRST + (index * size_of::<Block>()) as u32);
            assert_eq!(descriptor[1], TXDR);
            assert_eq!(descriptor[2], if index == 2 { 0 } else { address + 24 });
            assert_eq!(
                descriptor[3],
                if index == 2 { CONTROL } else { CONTROL | LINK }
            );
            assert_eq!(descriptor[4], [2, 4, BLOCK_FRAMES as u32 * 2][index]);
            assert_eq!(descriptor[5], 0);
            assert_eq!(frames.len() * 2, descriptor[4] as usize);
        }
        assert_eq!(descriptors[0].2, [[1, 2]]);
        assert_eq!(descriptors[1].2, [[3, 4], [0, 0]]);
        assert!(descriptors[2].2.iter().all(|frame| *frame == [0, 0]));

        assert_eq!(
            chain.refill_slots(|_| panic!("reachable storage")),
            Err(Error::Busy)
        );
        assert_eq!(chain.submit(), Err(Error::Busy));
        {
            let mut hw = hw.borrow_mut();
            assert_eq!(hw.get(LLP), DESCRIPTORS);
            assert_eq!(hw.get(CTL), CONTROL | LINK);
            assert_eq!(hw.get(CTL_H), 2);
            for event in 0..5 {
                assert_eq!(hw.get(RAW_TFR + event * 8), OTHER);
                assert_eq!(hw.get(MASK_TFR + event * 8), OTHER);
            }
            hw.set(FIFOLR, 7);
        }
        assert_eq!(chain.poll(), Ok(Event::Pending));
        assert_eq!(hw.borrow().get(XFER), 0);
        hw.borrow_mut().set(FIFOLR, 16);
        assert_eq!(chain.poll(), Ok(Event::Pending));

        // An intermediate block event is neither acknowledged nor a credit.
        hw.borrow_mut().set(RAW_TFR + 8, BIT | OTHER);
        clock.set(450);
        assert_eq!(chain.poll(), Ok(Event::Pending));
        assert_eq!(chain.state(), State::Finishing);
        assert_eq!(hw.borrow().get(RAW_TFR + 8), BIT | OTHER);

        {
            let mut hw = hw.borrow_mut();
            hw.set(LLP, 0);
            hw.set(CH_EN, 0);
            hw.set(RAW_TFR, BIT | OTHER);
        }
        assert_eq!(chain.poll(), Ok(Event::Pending));
        assert_eq!(chain.state(), State::Finishing);
        assert_eq!(hw.borrow().get(RAW_TFR), BIT | OTHER);
        hw.borrow_mut().set(CFG, 0x0840 | FIFO_EMPTY);
        assert_eq!(chain.poll(), Ok(Event::Pending));
        assert_eq!(chain.state(), State::Draining);
        assert_eq!(hw.borrow().get(RAW_TFR), OTHER);
        assert_eq!(hw.borrow().get(XFER), 1);
        hw.borrow_mut().set(FIFOLR, 0);
        assert_eq!(chain.poll(), Ok(Event::Pending));
        clock.set(472);
        assert_eq!(chain.poll(), Ok(Event::Complete { frames: 3 }));
        assert_eq!(chain.poll(), Ok(Event::Pending));
        assert_eq!(chain.state(), State::Stopped);
        let hw = hw.borrow();
        assert_eq!(hw.get(XFER), 0);
        assert_eq!(hw.get(DMACR), 0x001f_0007);
        assert_eq!(hw.get(DMA_CFG), 0);
        assert_eq!(
            hw.writes
                .iter()
                .filter(|write| **write == (CH_EN, WE | BIT))
                .count(),
            1
        );
    }

    #[test]
    fn refuses_a_foreign_claim_or_uncleared_event_before_enabling() {
        for (r, value, refuses_without_writes) in [
            (CH_EN, OTHER, true),
            (MASK_TFR, BIT, true),
            (RAW_ERR, BIT, false),
        ] {
            let hw = RefCell::new(Model::new());
            let mut io = Port(&hw);
            let clock = Cell::new(0);
            let mut chain = attach(&mut io, &clock);
            chain.refill_slots(|_| 1).unwrap();
            hw.borrow_mut().set(r, value);
            hw.borrow_mut().may_clear_dma_error = false;
            assert_eq!(
                chain.submit(),
                Err(if refuses_without_writes {
                    Error::Busy
                } else {
                    Error::Dma
                })
            );
            assert!(chain.fault().is_some());
            assert_eq!(hw.borrow().writes.is_empty(), refuses_without_writes);
            assert!(
                !hw.borrow()
                    .writes
                    .iter()
                    .any(|&(r, _)| r == CH_EN || r == XFER)
            );
        }
    }

    #[test]
    fn terminal_signals_can_arrive_in_different_orders() {
        // Each condition is observed first and last in one schedule.
        for first in 0..TERMINAL.len() {
            let hw = RefCell::new(Model::new());
            let mut io = Port(&hw);
            let clock = Cell::new(0);
            let mut chain = attach(&mut io, &clock);
            chain.refill_slots(|_| 1).unwrap();
            chain.submit().unwrap();
            hw.borrow_mut().set(FIFOLR, 16);
            assert_eq!(chain.poll(), Ok(Event::Pending));
            let writes = hw.borrow().writes.len();
            for (index, &(register, value)) in
                TERMINAL.iter().cycle().skip(first).take(4).enumerate()
            {
                hw.borrow_mut().set(register, value);
                clock.set(5_000 + index as u32);
                assert_eq!(chain.poll(), Ok(Event::Pending));
                if index < 3 {
                    assert_eq!(chain.state(), State::Finishing);
                    assert_eq!(chain.submit(), Err(Error::Busy));
                    assert_eq!(hw.borrow().writes.len(), writes);
                }
            }
            assert_eq!(chain.state(), State::Draining);
            assert_eq!(hw.borrow().get(RAW_TFR), OTHER);
        }
    }

    const DISABLED_FIFO_LOW: [(u32, u32); 7] = [
        (RAW_TFR, BIT | OTHER),
        (CH_EN, 0),
        (LLP, 0),
        (CFG, 0x0840),
        (RAW_BLOCK, BIT | OTHER),
        (SAR, FIRST + 2 * size_of::<Block>() as u32),
        (CTL_H, 960),
    ];

    #[test]
    fn retires_disabled_fifo_low_only_with_full_natural_tail_evidence() {
        for (register, value, expected) in [
            (RAW_TFR, BIT | OTHER, Ok(Event::Pending)),
            (RAW_TFR, OTHER, Ok(Event::Pending)),
            (RAW_BLOCK, OTHER, Ok(Event::Pending)),
            (CH_EN, BIT, Ok(Event::Pending)),
            (CH_EN, OTHER, Err(Error::Busy)),
            (LLP, DESCRIPTORS, Ok(Event::Pending)),
            (CFG, 0x0840 | SUSPEND, Ok(Event::Pending)),
            (SAR, SECOND, Ok(Event::Pending)),
            (CTL_H, 959, Ok(Event::Pending)),
            (XFER, 0, Ok(Event::Pending)),
            (RAW_ERR, BIT, Err(Error::Dma)),
        ] {
            let hw = RefCell::new(Model::new());
            let mut io = Port(&hw);
            let clock = Cell::new(0);
            let mut chain = attach(&mut io, &clock);
            chain.refill_slots(|_| 1).unwrap();
            chain.submit().unwrap();
            hw.borrow_mut().set(FIFOLR, 16);
            assert_eq!(chain.poll(), Ok(Event::Pending));
            for (reg, val) in DISABLED_FIFO_LOW {
                hw.borrow_mut().set(reg, val);
            }
            hw.borrow_mut().set(register, value);

            assert_eq!(chain.poll(), expected);
            if (register, value) == (RAW_TFR, BIT | OTHER) {
                assert_eq!(chain.state(), State::Draining);
                assert_eq!(hw.borrow().get(RAW_TFR), OTHER);
                assert_eq!(hw.borrow().get(RAW_BLOCK), OTHER);
            } else {
                assert_ne!(chain.state(), State::Draining, "{register:#x}");
                assert_ne!(hw.borrow().get(RAW_TFR), 0);
            }
        }
    }

    #[test]
    fn fifo_low_halt_requires_natural_terminal_before_suspend() {
        for suspended in [false, true] {
            let hw = RefCell::new(Model::new());
            let mut io = Port(&hw);
            let clock = Cell::new(0);
            let mut chain = attach(&mut io, &clock);
            chain.refill_slots(|_| 1).unwrap();
            chain.submit().unwrap();
            hw.borrow_mut().set(FIFOLR, 16);
            assert_eq!(chain.poll(), Ok(Event::Pending));
            if suspended {
                assert_eq!(chain.stop(), Ok(false));
                assert_ne!(hw.borrow().get(CFG) & SUSPEND, 0);
            }
            // Model all terminal registers, including a cleared suspend bit.
            for (reg, val) in DISABLED_FIFO_LOW {
                hw.borrow_mut().set(reg, val);
            }
            if suspended {
                clock.set(2_000);
                assert_eq!(chain.stop(), Err(Error::Halt));
                assert_eq!(chain.halt_detail(), 3);
                assert_ne!(hw.borrow().get(DMACR) & REQUEST, 0);
                assert_ne!(hw.borrow().get(RAW_TFR) & BIT, 0);
                assert_eq!(chain.stop(), Err(Error::Halt));
            } else {
                assert_eq!(chain.stop(), Ok(true));
                assert_eq!(hw.borrow().get(DMACR) & REQUEST, 0);
                assert_eq!(hw.borrow().get(RAW_TFR), OTHER);
            }
        }
    }

    #[test]
    fn incomplete_terminal_observation_hits_the_transfer_deadline() {
        let hw = RefCell::new(Model::new());
        let mut io = Port(&hw);
        let clock = Cell::new(u32::MAX - 20);
        let mut chain = attach(&mut io, &clock);
        chain.refill_slots(|_| 1).unwrap();
        chain.submit().unwrap();
        hw.borrow_mut().set(FIFOLR, 16);
        assert_eq!(chain.poll(), Ok(Event::Pending));
        let start = clock.get();
        hw.borrow_mut().set(RAW_TFR, BIT);
        clock.set(start.wrapping_add(7_010));
        assert_eq!(chain.poll(), Ok(Event::Pending));
        clock.set(start.wrapping_add(7_011)); // 481 frames at 96 kHz plus 2 ms.
        assert_eq!(chain.poll(), Err(Error::Deadline));
        assert_eq!(hw.borrow().get(RAW_TFR), BIT);
        assert_eq!(hw.borrow().get(CH_EN), BIT);
        assert_eq!(hw.borrow().get(XFER), 1);
        assert_eq!(
            chain.refill_slots(|_| panic!("arena remains owned")),
            Err(Error::Busy)
        );
    }

    #[test]
    fn terminal_transition_and_error_between_register_samples() {
        let hw = RefCell::new(Model::new());
        let mut io = Port(&hw);
        let clock = Cell::new(0);
        let mut chain = attach(&mut io, &clock);
        chain.refill_slots(|_| 1).unwrap();
        chain.submit().unwrap();
        hw.borrow_mut().set(FIFOLR, 16);
        assert_eq!(chain.poll(), Ok(Event::Pending));
        {
            let mut hw = hw.borrow_mut();
            for (register, value) in TERMINAL {
                hw.set(register, value);
            }
            hw.set(CH_EN, BIT);
            // Clear CH_EN just after the CPU samples its old enabled state.
            hw.update_on_read = Some((CH_EN, CH_EN, 0));
        }
        assert_eq!(chain.poll(), Ok(Event::Pending));
        assert_eq!(chain.state(), State::Finishing);
        assert_eq!(hw.borrow().get(RAW_TFR), BIT | OTHER);
        // A DMA error arrives after the initial error sample, as the final
        // FIFO-empty bit is read. It still wins over terminal completion.
        hw.borrow_mut().update_on_read = Some((CFG, RAW_ERR, BIT));
        assert_eq!(chain.poll(), Err(Error::Dma));
        assert_eq!(chain.fault(), Some(Error::Dma));
        assert_eq!(hw.borrow().get(RAW_TFR), BIT | OTHER);
        assert_eq!(hw.borrow().get(XFER), 1);
    }

    #[test]
    fn prefill_cancel_keeps_requests_until_fifo_empty_and_can_quarantine() {
        for drains in [false, true] {
            let hw = RefCell::new(Model::new());
            let mut io = Port(&hw);
            let clock = Cell::new(0);
            let mut chain = attach(&mut io, &clock);
            chain.refill_slots(|_| 1).unwrap();
            chain.submit().unwrap();
            assert_eq!(chain.stop(), Ok(false));
            assert_eq!(hw.borrow().get(CFG) & SUSPEND, SUSPEND);
            assert_eq!(hw.borrow().get(XFER), 1);
            assert_ne!(hw.borrow().get(DMACR) & REQUEST, 0);

            clock.set(1_999);
            assert_eq!(chain.stop(), Ok(false));
            clock.set(2_000);
            if drains {
                hw.borrow_mut().drain_prefill();
                assert_eq!(chain.stop(), Ok(true));
                assert_eq!(chain.state(), State::Stopped);
                assert_eq!(hw.borrow().get(CH_EN), 0);
                assert_eq!(hw.borrow().get(XFER), 0);
            } else {
                assert_eq!(chain.stop(), Err(Error::Halt));
                assert_eq!(chain.halt_detail(), 3);
                assert_eq!(chain.fault(), Some(Error::Halt));
                let writes = hw.borrow().writes.len();
                hw.borrow_mut().drain_prefill();
                assert_eq!(chain.stop(), Err(Error::Halt));
                assert_eq!(chain.submit(), Err(Error::Busy));
                assert_eq!(hw.borrow().writes.len(), writes);
                assert_eq!(hw.borrow().get(CH_EN), BIT);
            }
        }
    }

    #[test]
    fn refused_channel_programming_never_arms_and_stop_restores_configuration() {
        let hw = RefCell::new(Model::new());
        let mut io = Port(&hw);
        let clock = Cell::new(0);
        let mut chain = attach(&mut io, &clock);
        chain.refill_slots(|_| 1).unwrap();
        hw.borrow_mut().reject_write = Some(LLP);
        assert_eq!(chain.submit(), Err(Error::Start));
        assert_eq!(chain.stop(), Ok(true));
        assert_eq!(chain.fault(), Some(Error::Start));
        assert_eq!(chain.submit(), Err(Error::Busy));
        let hw = hw.borrow();
        assert!(
            !hw.writes
                .iter()
                .any(|&(r, _)| r == CH_EN || r == XFER || r == DMACR)
        );
        assert_eq!(hw.get(DMA_CFG), 0);
    }

    #[test]
    fn faults_on_late_terminal_observation_and_retains_first_error_on_failed_stop() {
        let hw = RefCell::new(Model::new());
        let mut io = Port(&hw);
        let clock = Cell::new(0);
        let mut chain = attach(&mut io, &clock);
        chain.refill_slots(|_| 1).unwrap();
        chain.submit().unwrap();
        hw.borrow_mut().set(FIFOLR, 16);
        assert_eq!(chain.poll(), Ok(Event::Pending));
        {
            let mut hw = hw.borrow_mut();
            hw.set(CH_EN, 0);
            hw.set(LLP, 0);
            hw.set(CFG, 0x0840 | FIFO_EMPTY);
            hw.set(RAW_TFR, BIT);
            hw.set(INTSR, 2);
            hw.may_clear_underrun = false;
        }
        assert_eq!(chain.poll(), Err(Error::Underrun));
        assert_eq!(chain.stop(), Ok(false));
        clock.set(2_000);
        assert_eq!(chain.stop(), Err(Error::Halt));
        assert_eq!(chain.fault(), Some(Error::Underrun));
        assert_eq!(chain.halt_detail(), 9);
    }
}

#[cfg(feature = "audio-engine-output-irq")]
#[test]
fn terminal_fault_halt_observes_refused_writes_and_preserves_foreign_dma() {
    let mut hw = Model::new();
    hw.set(XFER, 1);
    hw.set(DMACR, REQUEST | 7);
    hw.set(CH_EN, BIT);
    hw.set(DAR, TXDR);
    hw.set(CFG, FIFO_EMPTY);
    hw.may_stop_tx = false;
    hw.may_disable = false;
    let cell = RefCell::new(hw);
    assert_eq!(fault_halt(&mut Port(&cell)), 0b00111);
    assert_eq!(
        cell.borrow().writes,
        [(DMACR, 7), (XFER, 0), (CFG, SUSPEND), (CH_EN, WE)]
    );

    let mut hw = cell.borrow_mut();
    hw.writes.clear();
    hw.set(CLKGATE8, 4);
    hw.set(DAR, 0x6002_0200);
    drop(hw);
    assert_eq!(fault_halt(&mut Port(&cell)), 0);
    assert!(cell.borrow().writes.is_empty());
    assert_eq!(cell.borrow().get(CH_EN), BIT);
}
