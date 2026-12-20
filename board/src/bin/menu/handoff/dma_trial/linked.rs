//! One finite four-descriptor transaction, with no foreground service over two boundaries.
use super::{
    BLOCK_FRAMES, CORE_HZ, Error, HALT_LIMIT, LIMIT, MAX_POLLS, Port, Rate, SYSTICK, Snapshots,
    dma_error, read, ticks_since,
};
#[path = "rolling.rs"]
mod rolling;
use echolab_board::i2s::dma::chain::{Chain, Event, Storage};
pub(super) use rolling::irq_quiet;

const COUNTS: [usize; 3] = [BLOCK_FRAMES, 401, 463];
pub(super) const SOURCE_FRAMES: usize = COUNTS[0] + COUNTS[1] + COUNTS[2];
const SLOTS: usize = COUNTS.len() + 1;
const BASE: u32 = 0x0301_a000;
pub(super) const POOL: u32 = BASE + 32;
pub(super) const HIGH: u32 = POOL + size_of::<Storage<SLOTS>>() as u32;
pub(super) const DESCRIPTORS: u32 = POOL + (SLOTS * BLOCK_FRAMES * 8) as u32;
const DESCRIPTOR_BYTES: u32 = 24;
const _: () = assert!(
    BASE.is_multiple_of(32)
        && DESCRIPTORS + SLOTS as u32 * DESCRIPTOR_BYTES == HIGH
        && HIGH + 32 - BASE == 15_520
);
// Publish the actual Rust storage bounds for the linker layout checks. No
// allocated section: the Loader transfers RX only and run initializes SRAM.
core::arch::global_asm!(
    ".global __txl2_start, __txl2_end",
    ".set __txl2_start, {start}",
    ".set __txl2_end, {end}",
    start = const BASE,
    end = const HIGH + 32,
);
pub(super) const GAP_TICKS: u32 = CORE_HZ * 12 / 1000;
const TRANSFER_LIMIT: u32 = CORE_HZ * 30 / 1000;

fn marker(slot: usize, frame: usize) -> [u32; 2] {
    let tag = ((slot as u32 + 1) << 20) | ((frame as u32 + 1) << 8);
    [tag, tag | 0x8000_0000]
}

pub(super) fn payload_ok(prepared: usize) -> bool {
    (0..SLOTS).all(|slot| {
        (0..BLOCK_FRAMES).all(|frame| {
            let addr = POOL + ((slot * BLOCK_FRAMES + frame) * 8) as u32;
            let expected = if slot < prepared && frame < COUNTS[slot] {
                marker(slot, frame)
            } else {
                [0; 2]
            };
            [read(addr), read(addr + 4)] == expected
        })
    })
}

pub(super) fn terminal(first: bool) -> (u32, u32) {
    if first {
        (
            POOL + ((BLOCK_FRAMES + COUNTS[1]) * 8) as u32,
            (COUNTS[1] * 2) as u32,
        )
    } else {
        (DESCRIPTORS, (BLOCK_FRAMES * 2) as u32)
    }
}

pub(super) fn descriptors_ok(rolling: bool) -> bool {
    // Read back after retirement. CTL_H can carry DONE and a progress
    // count. Status updates are disabled, so the reserved sixth word
    // must still be zero.
    (0..SLOTS as u32).all(|slot| {
        let addr = DESCRIPTORS + slot * DESCRIPTOR_BYTES;
        let last = slot + 1 == SLOTS as u32;
        let terminal = last || (rolling && slot == 1);
        let next = if terminal { 0 } else { addr + DESCRIPTOR_BYTES };
        let control = if terminal { 0x0090_9125 } else { 0x1890_9125 };
        let count = if last {
            BLOCK_FRAMES
        } else {
            COUNTS[slot as usize]
        };
        let ctl_high = read(addr + 16);
        read(addr) == POOL + slot * (BLOCK_FRAMES * 8) as u32
            && read(addr + 4) == 0x4003_0024
            && read(addr + 8) == next
            && read(addr + 12) == control
            && ctl_high & !0x1fff == 0
            && ctl_high & 0x0fff <= (count * 2) as u32
            && read(addr + 20) == 0
    })
}

pub(super) fn foreground_gap() -> u32 {
    let start = read(SYSTICK);
    for _ in 0..MAX_POLLS {
        let elapsed = ticks_since(start);
        if elapsed >= GAP_TICKS {
            return elapsed;
        }
    }
    ticks_since(start)
}

#[inline(never)]
pub(super) fn transfer(
    io: &mut Port,
    rate: Rate,
    start: u32,
    rolling: bool,
    prepared: &mut usize,
    detail: &mut u32,
    snapshots: &Snapshots,
) -> (u32, bool, u32) {
    // SAFETY: run validated CAL reset, pads and inherited idle hardware,
    // and verified the reserved storage is all zero. No other operation
    // borrows this range. A failed stop quarantines it through this boot.
    let mut chain = match unsafe {
        Chain::attach(
            io,
            || ticks_since(start) / 48,
            rate,
            &mut *(POOL as *mut Storage<SLOTS>),
        )
    } {
        Ok(chain) => chain,
        Err(error) => return (dma_error(error), true, 0),
    };
    let prepare = COUNTS
        .into_iter()
        .enumerate()
        .try_for_each(|(slot, count)| {
            chain.refill_slots(|block| {
                for (frame, words) in block[..count].iter_mut().enumerate() {
                    *words = marker(slot, frame);
                }
                count
            })?;
            *prepared += 1;
            Ok(())
        });
    let submit = prepare.and_then(|()| {
        if rolling {
            chain.submit_bench(COUNTS[1])
        } else {
            chain.submit()
        }
    });
    let status = match submit {
        Ok(()) if rolling => {
            match rolling::run_irq(&mut chain, rate, start, super::rolling_evidence()) {
                Ok((frames, gap)) => {
                    *detail = gap;
                    return (0, true, frames);
                }
                Err(status) => status,
            }
        }
        Ok(()) => {
            let mut status = LIMIT;
            for _ in 0..MAX_POLLS {
                if ticks_since(start) >= TRANSFER_LIMIT {
                    break;
                }
                match chain.poll() {
                    Ok(Event::Pending) => {}
                    Ok(Event::Complete { frames }) => return (0, true, frames),
                    Err(error) => {
                        status = dma_error(error);
                        break;
                    }
                }
            }
            status
        }
        Err(error) => dma_error(error),
    };

    let halt_start = read(SYSTICK);
    if rolling || status == LIMIT || status == dma_error(Error::Deadline) {
        Snapshots::capture(&snapshots.deadline, rate);
    }
    for _ in 0..MAX_POLLS {
        if ticks_since(halt_start) >= HALT_LIMIT {
            break;
        }
        match chain.stop() {
            Ok(true) => return (status, true, 0),
            Ok(false) => {}
            Err(_) => break,
        }
    }
    *detail = chain.halt_detail();
    Snapshots::capture(&snapshots.halt, rate);
    (status, false, 0)
}
