//! One short, guarded reproduction of the first stock pin transition.
//! The electrical roles of these two pins remain unconfirmed.
use super::target::{DIRECTION, LATCH, PADS, check_bus, delay, read};
use echolab_board::registers::{GPIO_EXT_PORT_OFFSET, GPIO_SWPORT_DDR_OFFSET, GPIO1_BASE};

const DIR1: u32 = GPIO1_BASE + GPIO_SWPORT_DDR_OFFSET;
const PAD1: u32 = GPIO1_BASE + GPIO_EXT_PORT_OFFSET;
const HOLD_LOW: u32 = 1 << 4;
const TEST: u32 = 1 << 2;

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
    let mut status = Err(8);
    let directions = (read(DIR1) & HOLD_LOW) | (read(DIRECTION) & TEST);
    let levels = (read(PAD1) & HOLD_LOW) | (read(PADS) & TEST);
    if directions == (HOLD_LOW | TEST) && levels == 0 {
        update(LATCH, TEST, true);
        settle(4096);
        let levels = (read(PADS) & TEST) | (read(PAD1) & HOLD_LOW);
        if levels == TEST {
            #[cfg(feature = "dacid")]
            {
                status = super::id::read_registers();
            }
            #[cfg(not(feature = "dacid"))]
            {
                status = match super::target::probe() {
                    0 => Ok([0; 3]),
                    code => Err(code),
                };
            }
        }
    }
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
