//! One short, guarded reproduction of the first stock pin transition.
//! The electrical roles of these two pins remain unconfirmed.

use super::target::{DIRECTION, LATCH, PADS, check_bus, delay, read};
use opendac_board::registers::{CRU_BASE, GRF_GPIO1A_IOMUX, GRF_GPIO2A_IOMUX};
use opendac_board::registers::{GPIO_EXT_PORT_OFFSET, GPIO_SWPORT_DDR_OFFSET, GPIO1_BASE};

const DIR1: u32 = GPIO1_BASE + GPIO_SWPORT_DDR_OFFSET;
const PAD1: u32 = GPIO1_BASE + GPIO_EXT_PORT_OFFSET;
const HOLD_LOW: u32 = 1 << 4;
const TEST: u32 = 1 << 2;

const RAIL_SETTLE: usize = 4096; // 256 NOPs each, >20 ms at 48 MHz.

fn update(addr: u32, mask: u32, set: bool) {
    let old = read(addr);
    let new = if set { old | mask } else { old & !mask };
    // SAFETY: only aligned GPIO direction and latch registers are used.
    // Entry masks interrupts. The only affected bits are GPIO1.4 and GPIO2.2.
    #[expect(unsafe_code)]
    unsafe {
        (addr as *mut u32).write_volatile(new)
    };
}

fn settle(n: usize) {
    for _ in 0..n {
        delay();
    }
}

pub(super) fn run_with_id(dac_id: &mut Option<[u8; 3]>) -> Result<super::Reading, u8> {
    with_wake(false, || super::id::read_registers(dac_id))
}

pub(super) fn run_rail(
    tool: &mut super::ToolPlayback<'_>,
    observed: &mut u8,
    recovery: &mut super::AmpRecovery,
) -> Result<(), u8> {
    with_wake(true, || {
        super::id::prepare_rail()?;
        if pad_levels() != TEST {
            return Err(8);
        }
        update(GPIO1_BASE, HOLD_LOW, true);
        settle(RAIL_SETTLE);
        if pad_levels() != (TEST | HOLD_LOW) {
            return Err(8);
        }
        super::id::check_rail()?;
        if pad_levels() != (TEST | HOLD_LOW) {
            return Err(8);
        }

        settle(15_000);
        if pad_levels() != (TEST | HOLD_LOW) {
            return Err(8);
        }
        super::id::run_amp(tool, observed, recovery)
    })
}

#[inline(never)]
fn pad_levels() -> u32 {
    (read(PAD1) & HOLD_LOW) | (read(PADS) & TEST)
}

#[inline(never)]
fn claim_wake() -> Result<(), u8> {
    check_bus()?;
    // Never open a gated bank, change a mux, or take over an output.
    let gate = read(CRU_BASE + 0xa4) & (1 << 5);
    let mux1 = read(GRF_GPIO1A_IOMUX) & 0x0300;
    let mux2 = read(GRF_GPIO2A_IOMUX) & 0x0030;
    if gate | mux1 | mux2 != 0 {
        return Err(7);
    }
    let pin1 = (read(GPIO1_BASE) | read(DIR1) | read(PAD1)) & HOLD_LOW;
    let pin2 = (read(LATCH) | read(DIRECTION) | read(PADS)) & TEST;
    if pin1 | pin2 != 0 {
        return Err(7);
    }
    update(DIR1, HOLD_LOW, true);
    update(DIRECTION, TEST, true);
    settle(400);
    Ok(())
}

#[inline(never)]
fn raise_wake() -> bool {
    let directions = (read(DIR1) & HOLD_LOW) | (read(DIRECTION) & TEST);
    if directions != (HOLD_LOW | TEST) || pad_levels() != 0 {
        return false;
    }
    update(LATCH, TEST, true);
    settle(4096);
    pad_levels() == TEST
}

fn with_wake<T>(rail: bool, experiment: impl FnOnce() -> Result<T, u8>) -> Result<T, u8> {
    claim_wake()?;
    let wake_high = raise_wake();
    let status = if wake_high { experiment() } else { Err(8) };

    if rail {
        update(GPIO1_BASE, HOLD_LOW, false);
        settle(RAIL_SETTLE);
        let levels = pad_levels();
        let ordered = levels & HOLD_LOW == 0 && (!wake_high || levels & TEST != 0);
        let direction_restored = restore();
        let restored = pad_levels() | (read(GPIO1_BASE) & HOLD_LOW);
        if !ordered || !direction_restored || restored != 0 {
            return Err(9);
        }
    } else if !restore() {
        return Err(9);
    }
    status
}

#[inline(never)]
fn restore() -> bool {
    // All paths after claiming the pins converge here, including bus faults.
    update(LATCH, TEST, false);
    settle(400);
    update(DIRECTION, TEST, false);
    update(DIR1, HOLD_LOW, false);
    ((read(LATCH) | read(DIRECTION)) & TEST) | (read(DIR1) & HOLD_LOW) == 0
}
