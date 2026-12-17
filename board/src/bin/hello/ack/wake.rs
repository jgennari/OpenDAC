//! One short, guarded reproduction of the first stock pin transition.
//! The electrical roles of these two pins remain unconfirmed.
use super::target::{DIRECTION, LATCH, PADS, check_bus, delay, read};
use echolab_board::registers::{GPIO_EXT_PORT_OFFSET, GPIO_SWPORT_DDR_OFFSET, GPIO1_BASE};

const DIR1: u32 = GPIO1_BASE + GPIO_SWPORT_DDR_OFFSET;
const PAD1: u32 = GPIO1_BASE + GPIO_EXT_PORT_OFFSET;
const HOLD_LOW: u32 = 1 << 4;
const TEST: u32 = 1 << 2;
#[cfg(feature = "live-rail")]
const RAIL_SETTLE: usize = 4096; // 256 NOPs each, >20 ms at 48 MHz.

fn update(addr: u32, mask: u32, set: bool) {
    let old = read(addr);
    let new = if set { old | mask } else { old & !mask };
    // SAFETY: only aligned GPIO direction and latch registers are used.
    // Entry masks interrupts. The only affected bits are GPIO1.4 and GPIO2.2.
    unsafe { (addr as *mut u32).write_volatile(new) };
}

fn settle(n: usize) {
    for _ in 0..n {
        delay();
    }
}

pub(super) fn run() -> Result<super::Reading, u8> {
    run_inner(
        #[cfg(feature = "live-rx")]
        &mut None,
        #[cfg(feature = "live-sustain")]
        None,
        #[cfg(feature = "live-observe")]
        None,
    )
}

#[cfg(feature = "live-rx")]
pub(super) fn run_with_id(
    dac_id: &mut Option<[u8; 3]>,
    #[cfg(feature = "live-sustain")] poll: super::Poll<'_>,
) -> Result<super::Reading, u8> {
    run_inner(
        dac_id,
        #[cfg(feature = "live-sustain")]
        poll,
        #[cfg(feature = "live-observe")]
        None,
    )
}

pub(super) fn run_inner(
    #[cfg(feature = "live-rx")] dac_id: &mut Option<[u8; 3]>,
    #[cfg(feature = "live-sustain")] poll: super::Poll<'_>,
    #[cfg(feature = "live-observe")] observation: Option<&mut [u8; 6]>,
) -> Result<super::Reading, u8> {
    with_wake(
        #[cfg(feature = "live-observe")]
        observation,
        #[cfg(feature = "live-rail")]
        false,
        || {
            #[cfg(feature = "dacid")]
            return super::id::read_registers(
                #[cfg(feature = "live-rx")]
                dac_id,
                #[cfg(feature = "live-sustain")]
                poll,
            );
            #[cfg(not(feature = "dacid"))]
            match super::target::probe() {
                0 => Ok([0; 3]),
                code => Err(code),
            }
        },
    )
}

#[cfg(feature = "live-rail")]
pub(super) fn run_rail(
    #[cfg(feature = "live-bench")] bench: Option<&mut super::BenchPlayback<'_>>,
    #[cfg(feature = "live-amp")] observed: &mut u8,
    #[cfg(feature = "live-amp")] recovery: &mut super::AmpRecovery,
) -> Result<(), u8> {
    with_wake(None, true, || {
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
        #[cfg(feature = "live-amp")]
        {
            settle(15_000);
            if pad_levels() != (TEST | HOLD_LOW) {
                return Err(8);
            }
            super::id::run_amp(
                #[cfg(feature = "live-bench")]
                bench,
                observed,
                recovery,
            )?;
        }
        Ok(())
    })
}

fn pad_levels() -> u32 {
    (read(PAD1) & HOLD_LOW) | (read(PADS) & TEST)
}

fn with_wake<T>(
    #[cfg(feature = "live-observe")] mut observation: Option<&mut [u8; 6]>,
    #[cfg(feature = "live-rail")] rail: bool,
    experiment: impl FnOnce() -> Result<T, u8>,
) -> Result<T, u8> {
    check_bus()?;
    // Never open a gated bank, change a mux, or take over an output.
    let gate = read(0x4018_00a4) & (1 << 5);
    let mux1 = read(0x5001_0020) & 0x0300;
    let mux2 = read(0x5001_0040) & 0x0030;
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
    let directions = (read(DIR1) & HOLD_LOW) | (read(DIRECTION) & TEST);
    #[cfg(feature = "live-rail")]
    let mut wake_high = false;
    let status = (|| {
        if directions != (HOLD_LOW | TEST) || pad_levels() != 0 {
            return Err(8);
        }
        #[cfg(feature = "live-observe")]
        if let Some(row) = observation.as_deref_mut() {
            // Probe once with both pins confirmed low. A NACK is data.
            row[0] = u8::from(super::id::address_only()?);
        }
        update(LATCH, TEST, true);
        settle(4096);
        if pad_levels() != TEST {
            return Err(8);
        }
        #[cfg(feature = "live-rail")]
        {
            wake_high = true;
        }
        #[cfg(feature = "live-observe")]
        if let Some(row) = observation {
            super::id::observe(row)?;
        }
        experiment()
    })();
    #[cfg(feature = "live-rail")]
    if rail {
        update(GPIO1_BASE, HOLD_LOW, false);
        settle(RAIL_SETTLE);
        let levels = pad_levels();
        let ordered = levels & HOLD_LOW == 0 && (!wake_high || levels & TEST != 0);
        let status = restore(status);
        let restored = pad_levels() | (read(GPIO1_BASE) & HOLD_LOW);
        if !ordered || restored != 0 {
            return Err(9);
        }
        return status;
    }
    restore(status)
}

fn restore<T>(status: Result<T, u8>) -> Result<T, u8> {
    // All paths after claiming the pins converge here, including bus faults.
    update(LATCH, TEST, false);
    settle(400);
    update(DIRECTION, TEST, false);
    update(DIR1, HOLD_LOW, false);
    let restored = ((read(LATCH) | read(DIRECTION)) & TEST) | (read(DIR1) & HOLD_LOW);
    if restored != 0 {
        return Err(9);
    }
    status
}
