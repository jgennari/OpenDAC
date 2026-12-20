//! Fixed, prepublished two-bank IRQ bench. The foreground lends its pinned
//! stack context to IRQ 6 from CPSIE to CPSID. No foreground refill occurs.
use super::super::{DMA, EVIDENCE, LIMIT, RAW_ERR, RAW_TFR, write};
use super::{
    CORE_HZ, COUNTS, Error, MAX_POLLS, Port, Rate, SLOTS, SYSTICK, dma_error, read, ticks_since,
};
use core::arch::asm;
use echolab_board::i2s::dma::{
    State,
    chain::{Chain, Event},
};

const IRQ: u32 = 1 << 6;
const CH5: u32 = 1 << 5;
const CH5_WE: u32 = CH5 << 8;
const MASK_TFR: u32 = DMA + 0x310;
const MASK_ERR: u32 = DMA + 0x330;
const ISER: u32 = 0xe000_e100;
const ICER: u32 = 0xe000_e180;
const ICPR: u32 = 0xe000_e280;
const GAP: u32 = 600 * 48;
const LEAD: u32 = 430 * 48;
const SETTLE: u32 = 8 * 48;
const REARM_LIMIT: u32 = 25 * 48;
const EOF_LIMIT: u32 = 300 * 48;

// Exclusive scratch following the handoff state. Explicitly initialized
// while IRQ delivery is gated and scrubbed after the last use.
const DISPATCH: *mut Dispatch = 0x0300_7300 as *mut Dispatch;
type Bench<'a, C> = Chain<'a, Port, C, SLOTS>;

#[derive(Clone, Copy)]
struct Dispatch {
    context: *mut (),
    service: unsafe fn(*mut ()),
}

struct Run<'a, 'b, C> {
    chain: &'a mut Bench<'b, C>,
    handoff_entry: Option<u32>,
    rearm: Option<u32>,
    final_entry: Option<u32>,
    eof: Option<u32>,
    stop: Option<u32>,
    result: Result<u32, u32>,
}

pub(in super::super) fn irq_quiet() -> bool {
    let (primask, basepri, faultmask): (u32, u32, u32);
    // SAFETY: read-only inspection of the inherited exception masks.
    unsafe {
        asm!(
            "mrs {0}, primask", "mrs {1}, basepri", "mrs {2}, faultmask",
            out(reg) primask, out(reg) basepri, out(reg) faultmask,
            options(nostack, preserves_flags),
        )
    };
    let banks = (read(0xe000_e004) & 15) + 1;
    primask == 1
        && basepri == 0
        && faultmask == 0
        && banks <= 8
        && read(0xe000_e010) & 2 == 0
        && read(0xe000_ed04) & 0x9400_0000 == 0
        && (0..banks).all(|bank| read(ISER + bank * 4) == 0)
}

#[unsafe(no_mangle)]
extern "C" fn txr2_irq() {
    // SAFETY: IRQ 6 is only enabled with a published, exclusively lent Run.
    let dispatch = unsafe { DISPATCH.read_volatile() };
    unsafe { (dispatch.service)(dispatch.context) };
}

unsafe fn service<C: FnMut() -> u32>(context: *mut ()) {
    // SAFETY: the dispatch slot and pointer are set together before enabling
    // the line. Same-priority IRQ 6 cannot preempt itself.
    let run = unsafe { &mut *context.cast::<Run<'_, '_, C>>() };
    let entry = read(SYSTICK);
    if read(RAW_ERR) & CH5 != 0 || read(RAW_TFR) & CH5 == 0 {
        run.result = Err(dma_error(Error::Dma));
    } else if run.rearm.is_none() {
        run.handoff_entry = Some(entry);
        run.result = rollover(run, entry);
        if run.result.is_ok() {
            return;
        }
    } else {
        run.final_entry = Some(entry);
        run.result = drain(run, entry);
    }
    // Disable delivery on either final stop or fault. Leave the foreground
    // to restore the DMAC masks and run the existing bounded halt if needed.
    write(ICER, IRQ);
    sync_irq();
}

fn rollover<C: FnMut() -> u32>(run: &mut Run<'_, '_, C>, entry: u32) -> Result<u32, u32> {
    for _ in 0..8 {
        if ticks_since(entry) >= SETTLE {
            break;
        }
        if run.chain.rollover_bench().map_err(dma_error)? {
            if ticks_since(entry) > REARM_LIMIT {
                return Err(EVIDENCE);
            }
            run.rearm = Some(read(SYSTICK));
            return Ok(0);
        }
    }
    Err(EVIDENCE)
}

fn drain<C: FnMut() -> u32>(run: &mut Run<'_, '_, C>, entry: u32) -> Result<u32, u32> {
    for _ in 0..1024 {
        let elapsed = ticks_since(entry);
        if elapsed >= EOF_LIMIT || (run.eof.is_none() && elapsed >= SETTLE) {
            break;
        }
        match run.chain.poll().map_err(dma_error)? {
            Event::Complete { frames } => {
                run.stop = Some(read(SYSTICK));
                return Ok(frames);
            }
            Event::Pending if run.chain.state() == State::Draining => {
                run.eof.get_or_insert_with(|| read(SYSTICK));
            }
            Event::Pending => {}
        }
    }
    Err(EVIDENCE)
}

fn sync_irq() {
    // SAFETY: synchronize peripheral and exception control before proceeding.
    unsafe { asm!("dsb", "isb", options(nostack, preserves_flags)) };
}

fn elapsed(start: u32, at: u32) -> u32 {
    start.wrapping_sub(at) & 0xff_ffff
}

fn gap(start: u32, begin: u32) -> (u32, u32) {
    for _ in 0..MAX_POLLS {
        if ticks_since(start) >= begin {
            break;
        }
    }
    let from = read(SYSTICK);
    for _ in 0..MAX_POLLS {
        if ticks_since(from) >= GAP {
            break;
        }
    }
    (elapsed(start, from), ticks_since(start))
}

pub(super) fn run_irq<C: FnMut() -> u32>(
    chain: &mut Bench<'_, C>,
    rate: Rate,
    deadline: u32,
    evidence: &core::cell::Cell<[u32; 12]>,
) -> Result<(u32, u32), u32> {
    for _ in 0..MAX_POLLS {
        if ticks_since(deadline) >= CORE_HZ / 250 {
            return Err(LIMIT);
        }
        chain.poll().map_err(dma_error)?;
        if chain.state() == State::Finishing {
            break;
        }
    }
    if chain.state() != State::Finishing {
        return Err(LIMIT);
    }
    let start = read(SYSTICK);
    let ticks = |frames: usize| (u64::from(CORE_HZ) * frames as u64 / u64::from(rate.hz())) as u32;
    let first = ticks(COUNTS[0] + COUNTS[1]) - LEAD;
    let final_ = ticks(super::SOURCE_FRAMES + super::super::BLOCK_FRAMES) - LEAD;
    let mut run = Run {
        chain,
        handoff_entry: None,
        rearm: None,
        final_entry: None,
        eof: None,
        stop: None,
        result: Err(LIMIT),
    };
    let dispatch = Dispatch {
        context: (&raw mut run).cast(),
        service: service::<C>,
    };
    // SAFETY: IRQ state has passed the isolation gates. All accesses to Run
    // from here until CPSID are in IRQ 6. It remains at this stack address.
    unsafe { DISPATCH.write_volatile(dispatch) };
    write(MASK_ERR, CH5_WE | CH5);
    write(MASK_TFR, CH5_WE | CH5);
    write(ISER, IRQ);
    sync_irq();
    let enabled = read(MASK_ERR) & CH5 != 0 && read(MASK_TFR) & CH5 != 0 && read(ISER) & IRQ != 0;
    let windows = enabled.then(|| {
        // SAFETY: only the dedicated IRQ may run while Thread mode spins.
        unsafe { asm!("cpsie i", "isb", options(nostack, preserves_flags)) };
        let first = gap(start, first);
        let last = gap(start, final_);
        unsafe { asm!("cpsid i", options(nostack, preserves_flags)) };
        (first, last)
    });
    write(ICER, IRQ);
    write(MASK_ERR, CH5_WE);
    write(MASK_TFR, CH5_WE);
    sync_irq();
    write(ICPR, IRQ);
    sync_irq();
    // SAFETY: IRQ is gated. A future run overwrites both dispatch words.
    unsafe { DISPATCH.cast::<[u32; 2]>().write_volatile([0; 2]) };

    let ((a, b), (c, d)) = windows.ok_or(EVIDENCE)?;
    let stamp = |at: Option<u32>| at.map_or(u32::MAX, |at| elapsed(start, at));
    evidence.set([
        rate.hz(),
        a,
        b,
        c,
        d,
        stamp(run.handoff_entry),
        stamp(run.rearm),
        stamp(run.final_entry),
        stamp(run.eof),
        stamp(run.stop),
        start,
        GAP,
    ]);
    let frames = run.result?;
    let inside = |at: Option<u32>, lo, hi| {
        at.is_some_and(|at| {
            let at = elapsed(start, at);
            lo < at && at < hi
        })
    };
    let min_gap = (b - a).min(d - c);
    if min_gap < GAP
        || !inside(run.handoff_entry, a, b)
        || !inside(run.rearm, a, b)
        || !inside(run.final_entry, c, d)
        || !inside(run.eof, c, d)
        || !inside(run.stop, c, d)
    {
        return Err(EVIDENCE);
    }
    Ok((frames, min_gap))
}
