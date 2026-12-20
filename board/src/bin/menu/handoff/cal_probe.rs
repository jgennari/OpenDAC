//! One silent CAL handshake while the standalone monitor owns both RAM spans.
use core::num::NonZeroU32;
use echolab::live::Report;
use echolab_board::core_start::{self, Cleanup, MARKER_LINE, Outcome, STACK};
use echolab_board::decode_core::boot::synchronize_before_release;

const RX: core::ops::Range<u32> = 0x0305_0000..0x0305_f000;
const GATE0: u32 = 0x4018_0080;
const RESET3: u32 = 0x4018_00cc;
const CURRENT: u32 = 0xe000_e018;
const COUNTER_MASK: u32 = 0xff_ffff;
const TIMEOUT: NonZeroU32 = NonZeroU32::new(48_000).unwrap(); // 1 ms at 48 MHz
const POLLS: NonZeroU32 = NonZeroU32::new(4096).unwrap();

// These words border the Core B stack and the words published by each core.
const GUARDS: [u32; 3] = [STACK.start - 4, STACK.start, MARKER_LINE.end - 4];
const COMMAND_STACK: core::ops::Range<u32> = 0x0300_8000..0x0300_a000;
const _: () = assert!(COMMAND_STACK.start == MARKER_LINE.end);

pub(super) fn reply(request: &Report, words: [u32; 14]) -> Report {
    let mut out = *request;
    out[1] = 0x95;
    out[4..8].copy_from_slice(b"CBP1");
    for (dst, word) in out[8..].chunks_exact_mut(4).zip(words) {
        dst.copy_from_slice(&word.to_le_bytes());
    }
    out
}

fn read(address: u32) -> u32 {
    // SAFETY: all call sites name guarded aligned MMIO or reserved SRAM.
    unsafe { (address as *const u32).read_volatile() }
}

fn write_reserved(address: u32, word: u32) {
    // SAFETY: callers restrict writes to reserved SRAM with CAL held in reset.
    unsafe { (address as *mut u32).write_volatile(word) };
}

fn settled() {
    // 256 iterations at >= 1 core cycle each exceed 5 us at 48 MHz.
    // The bound is independent of SysTick progress.
    let loops = 256u32;
    // SAFETY: the bounded Thumb loop clobbers only its own scratch register and flags.
    unsafe {
        core::arch::asm!(
            "2:", "subs {loops}, #1", "bne 2b",
            loops = inout(reg) loops => _, options(nomem, nostack)
        );
    }
}

#[inline(never)]
fn prepare(out: &mut [u32; 14]) -> bool {
    // SAFETY: the polled, interrupt-masked monitor serializes power and CRU access.
    let cal = unsafe { core_start::capture_hardware() };
    if let Err(refusal) = cal.validate() {
        out[0] = super::refusal_code(refusal);
        return false;
    }

    // The high RAM reset is SOFTRST2[2]; the parent high clock is CLKGATE4[9].
    if cal.resets[1] & 4 != 0 || cal.gates[2] & (1 << 9) != 0 {
        out[0] = 5;
        return false;
    }

    // Neither controller may own a transfer. Read only when its register
    // clock is ungated and reset is released (TRM chapters 3 and 8).
    for (base, channels, accessible) in [
        (
            0x6000_0000,
            0x3f,
            cal.gates[5] & (1 << 13) == 0 && cal.resets[0] & 1 == 0,
        ),
        (
            0x0107_0000,
            0x03,
            cal.gates[2] & (1 << 11) == 0 && cal.resets[2] & (1 << 7) == 0,
        ),
    ] {
        if accessible {
            let enabled = read(base + 0x398) & 1;
            let active = read(base + 0x3a0) & channels;
            if enabled | active != 0 {
                out[..4].copy_from_slice(&[15, 0, base, (enabled << 16) | active]);
                return false;
            }
        }
    }

    out[6] = cal.gates[0];
    out[7] = cal.resets[2];

    // Check both ends of the alternate stack before handing SP to it.
    let ends = [COMMAND_STACK.start, COMMAND_STACK.end - 4];
    let saved = ends.map(read);
    let test = [!saved[0], saved[1] ^ 0x5a5a_a5a5];
    for (address, word) in ends.into_iter().zip(test) {
        write_reserved(address, word);
    }
    synchronize_before_release();
    let reachable = ends.map(read) == test;
    for (address, word) in ends.into_iter().zip(saved) {
        write_reserved(address, word);
    }
    synchronize_before_release();
    if !reachable || ends.map(read) != saved {
        out[0] = 14;
        return false;
    }
    true
}

// The boot image needs more stack than EP0 can lend. Use this diagnostic's
// command-only Core A stack in SYSRAM0 immediately above the marker.
// AAPCS on both sides: r0 is the result pointer and each stack is 8-byte aligned.
core::arch::global_asm!(
    r#".pushsection .text.cal_probe_stack, "ax", %progbits"#,
    ".thumb",
    ".global cal_probe_call",
    ".thumb_func",
    "cal_probe_call:",
    "push {{r4, lr}}",
    "mov r4, sp",
    "ldr r1, ={stack_end}",
    "mov sp, r1",
    "bl {entry}",
    "mov sp, r4",
    "pop {{r4, pc}}",
    ".ltorg",
    ".popsection",
    entry = sym run_on_probe_stack,
    stack_end = const COMMAND_STACK.end,
);

unsafe extern "C" {
    fn cal_probe_call(out: &mut [u32; 14]);
}

#[inline(never)]
pub(super) fn run() -> [u32; 14] {
    let mut out = [0; 14];
    if prepare(&mut out) {
        // SAFETY: prepare verified bounded access and DMA/CAL quiescence.
        // Foreground USB dispatch owns the command stack with PRIMASK set.
        unsafe { cal_probe_call(&mut out) };
    }
    out
}

extern "C" fn run_on_probe_stack(out: &mut [u32; 14]) {
    let original = GUARDS.map(read);
    let sentinels = original.map(|old| !old);
    for (address, word) in GUARDS.into_iter().zip(sentinels) {
        write_reserved(address, word);
    }
    synchronize_before_release();
    if GUARDS.map(read) != sentinels {
        out[0] = 14;
    } else {
        out[5] = 1;
        let mut prev = read(CURRENT);
        let mut ticks = 0u32;
        // SAFETY: fresh Loader preflight, DMA quiescence, foreground-only
        // execution and exclusive CAL allocations in this diagnostic profile.
        // The probe entries are in the normal resident RX below .high_page.
        let result = unsafe {
            core_start::run_hardware_probe(
                RX,
                TIMEOUT,
                POLLS,
                || {
                    let now = read(CURRENT);
                    ticks = ticks.wrapping_add(prev.wrapping_sub(now) & COUNTER_MASK);
                    prev = now;
                    ticks
                },
                settled,
            )
        };

        match result {
            Err(refusal) => out[0] = super::refusal_code(refusal),
            Ok(report) => {
                let (outcome, detail0, detail1) = match report.outcome {
                    Outcome::Ready => (0, 0, 0),
                    Outcome::ClockGateReadback(word) => (8, word, 0),
                    Outcome::ResetReadback(word) => (9, word, 0),
                    Outcome::SramReadback(address) => (10, address, 0),
                    Outcome::UnexpectedMarker(word) => (11, word, 0),
                    Outcome::CoreFault(status) => (12, status, 0),
                    Outcome::Timeout { marker, status } => (13, marker, status),
                };
                let (cleanup, detail) = match report.cleanup {
                    Cleanup::Restored => (1, 0),
                    Cleanup::ResetUnconfirmed(word) => (2, word),
                    Cleanup::GateUnconfirmed(word) => (3, word),
                };
                out[..5].copy_from_slice(&[outcome, cleanup, detail0, detail1, detail]);
            }
        }
    }

    out[8] = read(GATE0);
    out[9] = read(RESET3);
    if out[6..8] == out[8..10] {
        out[5] |= 4;
    }
    // A missing reset readback means Core B can still access the reservation.
    // Leave all SRAM quarantined and return to the USB foreground loop.
    if out[1] >= 2 || out[9] & 4 == 0 {
        return;
    }

    let intact = GUARDS.map(read) == sentinels;
    for (address, word) in GUARDS.into_iter().zip(original) {
        write_reserved(address, word);
    }
    synchronize_before_release();
    out[10] = read(MARKER_LINE.start);
    if intact && GUARDS.map(read) == original {
        out[5] |= 2;
    }
    if out[5] != 7 || (out[0] == 0 && out[10] != u32::from_le_bytes(*b"CALB")) {
        out[0] = 14;
    }
}
