//! One HP cycle (muted unless built with live-tone) for an authorized, unloaded scope bench.
//! No onboard voltage measurement or independent isolation. See docs/rail-bench.md.
use super::super::super::AmpRecovery;
use super::{
    CLASS_H, HEADPHONE, IRQ1, IRQ2, MASK1, MUTE, PAD, POWER, SOURCE, checked, delay,
    finish_receiver, power_asp, preflight, prepare_receiver, route, sample_register,
    write_register,
};

const START_FAULT: u8 = 40;
// 41 was ambiguous on the first physical cycle. Keep it reserved.
const DOWN_MUTE: u8 = 42;
const UNMASK: u8 = 43;
const DISCARD_CLOCK: u8 = 44;
const BASELINE_CLOCK: u8 = 45;
const STALE_DONE: u8 = 46;
const MUTE_LOST: u8 = 47;
const HP_CHANGED: u8 = 48;
const HP_DOWN: u8 = 49;
const POLL_CLOCK: u8 = 50;
const DONE_TIMEOUT: u8 = 51;
const HP_RECHECK: u8 = 52;
const ASP_DOWN: u8 = 53;
const RESTORE_MASK: u8 = 54;
const CLEANUP_UNCONFIRMED: u8 = 0x80;
const VENDOR_GATE: u32 = 0x010010;
const HP_START: u32 = 0x080032;
const HP_STOP: u32 = 0x080046;
const MUTE_GUARD: usize = 28_125; // 150 ms of NOPs at the guarded 48 MHz handoff.
const PDN_GUARD: usize = 1500; // 8 ms.

fn read<const TX: bool>(reg: u32) -> Result<u8, u8> {
    sample_register::<TX>((reg >> 16) as u8, reg as u8)
}

fn expect(reg: u32, expected: u8, fault: u8) -> Result<(), u8> {
    if read::<true>(reg)? != expected {
        return Err(fault);
    }
    Ok(())
}

fn set(reg: u32, value: u8, fault: u8) -> Result<(), u8> {
    write_register::<true>(reg, value)?;
    expect(reg, value, fault)
}

fn wait(iterations: usize) -> Result<(), u8> {
    for _ in 0..iterations {
        route::service()?;
        delay();
    }
    Ok(())
}

fn status(fault: u8) -> Result<u8, u8> {
    let flags = read::<true>(IRQ1)?;
    if flags & 0x0a != 0 {
        return Err(fault);
    }
    Ok(flags)
}

fn start(
    #[cfg(feature = "live-bench")] bench: Option<&mut super::super::super::BenchPlayback<'_>>,
    restore_start: &mut bool,
    hp_possible: &mut bool,
) -> Result<(), u8> {
    for (reg, value) in [
        (IRQ2, 0),
        (SOURCE, 4),
        (PAD, 2),
        (CLASS_H, 0x1f),
        (HEADPHONE, 0x10),
        (0x090001, 0x78),
        (0x090002, 0x78),
        (MUTE, 0xab),
        (POWER, 0xb6),
    ] {
        expect(reg, value, START_FAULT)?;
    }
    status(START_FAULT)?;

    // Mark before attempting the write. A reported bus fault can follow acceptance.
    *hp_possible = true;
    set(POWER, 0xa6, START_FAULT)?;
    wait(2250)?; // 12 ms.
    write_register::<true>(HP_START, 0)?;
    write_register::<true>(VENDOR_GATE, 0)?;
    *restore_start = false;

    expect(POWER, 0xa6, START_FAULT)?;
    expect(MUTE, 0xab, START_FAULT)?;
    status(START_FAULT)?;
    expect(IRQ2, 0, START_FAULT)?;
    #[cfg(feature = "live-bench")]
    if let Some(playback) = bench {
        loop {
            scope_test(Some(playback))?;
            // Continue transmitting zeroes while waiting for a fresh plan.
            let mut ticks = 0u8;
            loop {
                if ticks == 0 {
                    if (playback.poll)(&mut playback.renderer, true) {
                        return Ok(());
                    }
                    if playback.renderer.frames_sent() == 0 {
                        break;
                    }
                }
                route::service()?;
                delay();
                ticks = (ticks + 1) & 15;
            }
        }
    }
    #[cfg(feature = "live-tone")]
    scope_test(
        #[cfg(feature = "live-bench")]
        None,
    )?;
    Ok(())
}

#[cfg(feature = "live-tone")]
fn scope_test(
    #[cfg(feature = "live-bench")] mut bench: Option<&mut super::super::super::BenchPlayback<'_>>,
) -> Result<(), u8> {
    // -18 dB on both channels. Do not unmute on a failed check.
    for reg in [0x090001, 0x090002] {
        set(reg, 0x24, START_FAULT)?;
    }
    expect(CLASS_H, 0x1f, START_FAULT)?;
    expect(HEADPHONE, 0x10, START_FAULT)?;
    expect(POWER, 0xa6, START_FAULT)?;
    expect(MUTE, 0xab, START_FAULT)?;
    if status(START_FAULT)? != 0x10 {
        return Err(START_FAULT);
    }
    expect(IRQ2, 0, START_FAULT)?;
    // Keep the output muted if Stop or loader reset arrived during setup.
    #[cfg(feature = "live-bench")]
    if let Some(playback) = bench.as_mut() {
        if (playback.poll)(&mut playback.renderer, false) {
            // A queued cancellation still owes the conservative gain restore.
            for reg in [0x090001, 0x090002] {
                set(reg, 0x78, START_FAULT)?;
            }
            return Ok(());
        }
        route::service()?;
        super::super::super::target::delay();
    }
    // Always attempt immediate remute, even on a failed unmute readback
    // or TX fault. The caller also runs the emergency shutdown on error.
    let result = set(MUTE, 0xac, START_FAULT).and_then(|()| {
        #[cfg(feature = "live-bench")]
        if let Some(playback) = bench {
            return route::bench_burst(playback);
        }
        route::scope_burst()
    });
    emergency_write(MUTE, 0xab);
    result?;
    expect(MUTE, 0xab, START_FAULT)?;
    expect(IRQ2, 0, START_FAULT)?;
    for reg in [0x090001, 0x090002] {
        set(reg, 0x78, START_FAULT)?;
    }
    Ok(())
}

// Retain the triggering readback even if emergency shutdown succeeds.
fn expect_down(observed: &mut u8, reg: u32, expected: u8, fault: u8) -> Result<(), u8> {
    *observed = read::<true>(reg)?;
    if *observed != expected {
        return Err(fault);
    }
    Ok(())
}

fn set_down(observed: &mut u8, reg: u32, value: u8, fault: u8) -> Result<(), u8> {
    write_register::<true>(reg, value)?;
    expect_down(observed, reg, value, fault)
}

fn status_down(observed: &mut u8, fault: u8) -> Result<u8, u8> {
    *observed = read::<true>(IRQ1)?;
    if *observed & 0x0a != 0 {
        return Err(fault);
    }
    Ok(*observed)
}

fn shutdown(
    #[cfg(feature = "live-bench")] mut bench: Option<&mut super::super::super::BenchPlayback<'_>>,
    asp_down: &mut bool,
    observed: &mut u8,
) -> Result<(), u8> {
    write_register::<true>(VENDOR_GATE, 0x99)?;
    write_register::<true>(HP_STOP, 0x21)?;
    set_down(observed, MUTE, 0xab, DOWN_MUTE)?;
    #[cfg(not(feature = "live-bench"))]
    wait(MUTE_GUARD)?;
    #[cfg(feature = "live-bench")]
    if let Some(playback) = bench.as_mut() {
        // Give the host time to read the Stop/Loader acknowledgement with
        // the codec muted and all shutdown guard timings still enforced.
        for remaining in (0..MUTE_GUARD).rev() {
            route::service()?;
            if remaining % 32 == 0 {
                (playback.poll)(&mut playback.renderer, false);
            }
            delay();
        }
    } else {
        wait(MUTE_GUARD)?;
    }

    set_down(observed, MASK1, 0xe6, UNMASK)?;
    status_down(observed, DISCARD_CLOCK)?;
    if status_down(observed, BASELINE_CLOCK)? & 1 != 0 {
        return Err(STALE_DONE);
    }
    expect_down(observed, MUTE, 0xab, MUTE_LOST)?;
    expect_down(observed, POWER, 0xa6, HP_CHANGED)?;
    set_down(observed, POWER, 0xb6, HP_DOWN)?;
    // Only Signal Bench may substitute elapsed time for the missing
    // completion bit. Legacy diagnostics and emergency recovery stay strict.
    #[cfg(feature = "live-bench")]
    let strict = bench.is_none();
    #[cfg(not(feature = "live-bench"))]
    let strict = true;
    if strict {
        wait(PDN_GUARD)?;
        poll_done(|| status_down(observed, POLL_CLOCK), wait)?;
    }
    #[cfg(feature = "live-bench")]
    if let Some(playback) = bench {
        wait(18_750)?; // 100 ms minimum at 48 MHz, keep servicing TX.
        playback.timed = match status_down(observed, POLL_CLOCK)? {
            0x11 => false,
            0x10 => true, // XTAL_READY alone on this Nano
            _ => return Err(DONE_TIMEOUT),
        };
        expect_down(observed, IRQ2, 0, POLL_CLOCK)?;
        expect_down(observed, MUTE, 0xab, MUTE_LOST)?;
    }
    expect_down(observed, POWER, 0xb6, HP_RECHECK)?;
    set_down(observed, POWER, 0xf6, ASP_DOWN)?;
    *asp_down = true;
    write_register::<true>(HP_STOP, 0x20)?;
    write_register::<true>(VENDOR_GATE, 0)?;
    set_down(observed, MASK1, 0xe7, RESTORE_MASK)
}

fn poll_done(
    mut status: impl FnMut() -> Result<u8, u8>,
    mut wait: impl FnMut(usize) -> Result<(), u8>,
) -> Result<(), u8> {
    for sample in 0..101 {
        if sample != 0 {
            wait(188)?; // At least 1 ms.
        }
        if status()? & 1 != 0 {
            return Ok(());
        }
    }
    Err(DONE_TIMEOUT)
}

fn emergency_read(reg: u32) -> Result<u8, u8> {
    // A failed STOP can follow a consumed sticky bit. Never replace
    // that uncertainty with a second, apparently clean status sample.
    if reg == IRQ1 {
        return read::<true>(reg);
    }
    read::<true>(reg).or_else(|_| read::<false>(reg))
}

fn emergency_status() -> Result<u8, u8> {
    let flags = emergency_read(IRQ1)?;
    if flags & 0x0a != 0 {
        return Err(POLL_CLOCK);
    }
    Ok(flags)
}

fn emergency_write(reg: u32, value: u8) {
    // A TX fault must not prevent a bounded attempt at the same safe write.
    let _ = write_register::<true>(reg, value).or_else(|_| write_register::<false>(reg, value));
}

fn emergency_wait(iterations: usize) {
    for _ in 0..iterations {
        let _ = route::service();
        delay();
    }
}

fn emergency_down(asp_down: &mut bool, timed_out: bool, recovery: &mut AmpRecovery) {
    let [
        version,
        result,
        count,
        first,
        last,
        union,
        b6,
        f6,
        _,
        irq2,
        irq2_failed,
    ] = recovery;
    *version = 1;

    // DONE_TIMEOUT is reached only after a clean baseline, confirmed B6 and
    // the guard. Preserve that request and its sticky completion. Discarding
    // status and writing B6 again could lose the only power-down edge.
    let armed = if timed_out {
        emergency_wait(MUTE_GUARD);
        true
    } else {
        emergency_write(VENDOR_GATE, 0x99);
        emergency_write(HP_STOP, 0x21);
        emergency_write(MUTE, 0xab);
        emergency_wait(MUTE_GUARD);
        emergency_write(MASK1, 0xe6);
        let unmasked = emergency_read(MASK1) == Ok(0xe6);
        let discarded = emergency_status().is_ok();
        let fresh = emergency_status().is_ok_and(|flags| flags & 1 == 0);
        emergency_write(POWER, 0xb6);
        emergency_wait(PDN_GUARD);
        unmasked && discarded && fresh
    };
    if !armed {
        *result = 1;
        return;
    }

    let poll = poll_done(
        || {
            let flags = emergency_read(IRQ1).map_err(|_| 3)?;
            if *count == 0 {
                *first = flags;
            }
            *count += 1;
            *last = flags;
            *union |= flags;
            if flags & 0x0a != 0 { Err(4) } else { Ok(flags) }
        },
        |iterations| {
            emergency_wait(iterations);
            Ok(())
        },
    );
    // IRQ2 is read-to-clear. Sample once with TX serviced, regardless of
    // the poll outcome, and keep the result out of the power-down decision.
    match read::<true>(IRQ2) {
        Ok(flags) => *irq2 = flags,
        Err(_) => *irq2_failed = 1,
    }
    if let Err(code) = poll {
        *result = code;
        if code == DONE_TIMEOUT {
            // Separate loss of the request from loss of its completion.
            // A retained request alone never authorizes F6.
            *result = 2;
            if let Ok(value) = read::<true>(POWER) {
                *b6 = value;
            }
        }
        return;
    }
    match emergency_read(POWER) {
        Ok(value) => *b6 = value,
        Err(_) => {
            *result = 5;
            return;
        }
    }
    if *b6 != 0xb6 {
        *result = 6;
        return;
    }
    emergency_write(POWER, 0xf6);
    *result = match emergency_read(POWER) {
        Ok(value) => {
            *f6 = value;
            *asp_down = value == 0xf6;
            if *asp_down { 9 } else { 8 }
        }
        Err(_) => 7,
    };
}

pub(in super::super) fn run(
    #[cfg(feature = "live-bench")] mut bench: Option<&mut super::super::super::BenchPlayback<'_>>,
    observed: &mut u8,
    recovery: &mut AmpRecovery,
) -> Result<(), u8> {
    preflight()?;
    let mut hp_possible = false;
    let mut asp_down = false;
    let mut restore_start = false;
    let result = prepare_receiver().and_then(|()| {
        // Cirrus Example 5-5 brackets BOTH ASP and HP power-up.
        // Arm cleanup before the first write in case the device accepted it.
        restore_start = true;
        write_register::<false>(VENDOR_GATE, 0x99)?;
        write_register::<false>(HP_START, 0x20)?;
        if power_asp()? != 0 {
            return Err(START_FAULT);
        }
        route::with_tx(|| {
            let result = start(
                #[cfg(feature = "live-bench")]
                bench.as_deref_mut(),
                &mut restore_start,
                &mut hp_possible,
            )
            .and_then(|()| {
                shutdown(
                    #[cfg(feature = "live-bench")]
                    bench,
                    &mut asp_down,
                    observed,
                )
            });
            if result.is_err() {
                if hp_possible && !asp_down {
                    emergency_down(&mut asp_down, result == Err(DONE_TIMEOUT), recovery);
                }
                if restore_start {
                    emergency_write(HP_START, 0);
                }
                if hp_possible {
                    emergency_write(HP_STOP, 0x20);
                }
                if restore_start || hp_possible {
                    emergency_write(VENDOR_GATE, 0);
                    restore_start = false;
                }
            }
            result.map(|()| [0; 4])
        })
    });
    // A fault before the TX closure must also close the temporary gate.
    if restore_start {
        let _ = write_register::<false>(HP_START, 0);
        let _ = write_register::<false>(VENDOR_GATE, 0);
    }
    if !hp_possible {
        asp_down = checked(POWER, 0xf6, 26).is_ok();
    }
    // On failure after possible A6, ASP or clock writes require confirmed F6.
    // Preserve the first failure while still attempting cleanup.
    let cleanup = finish_receiver(asp_down, true);
    if recovery[0] != 0 {
        recovery[8] = cleanup.err().unwrap_or(0);
    }
    match (result, cleanup) {
        (Err(code), Err(_)) => Err(code | CLEANUP_UNCONFIRMED),
        (Err(code), Ok(())) => Err(code),
        (Ok(_), status) => status,
    }
}
