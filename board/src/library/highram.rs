//! Reversible address-line checks for the Nano catalog and playback screens.

mod screens;
pub use screens::prove_screens;

use opendac::nano_layout::{
    CAL_RETAINED_BASE as COMPANION_START, CAL_RX_BASE as CAL_EXEC_START, COMPANION_END,
    CORE_A_EXTENSION_BASE as CAL_SOURCE_LIMIT,
};

use crate::core_start::{Handoff, ReadRegisters, Refusal};

const PAGE: u32 = 0x1000;
const HIGH_START: u32 = crate::memory::HIGHRAM0.start;
const HIGH_END: u32 = crate::memory::HIGHRAM1.end;
pub const START: u32 = 0x0103_f000;
pub const END: u32 = 0x0105_f000;
const HIGH_PAGES: usize = ((HIGH_END - HIGH_START) / PAGE) as usize;
const WITNESSES: usize = HIGH_PAGES + ((COMPANION_END - COMPANION_START) / PAGE) as usize;
const CLKSEL1: u32 = 0x4018_0018;

const _: () = assert!(END == HIGH_END - PAGE);

pub struct Bounds {
    pub start: u32,
    pub end: u32,
    pub cal_source: u32,
    pub cal_limit: u32,
    pub cal_base: u32,
    pub cal_end: u32,
}

impl Bounds {
    fn valid(self) -> bool {
        self.start == START
            && self.end == END
            && self.cal_source == COMPANION_START
            && self.cal_limit > self.cal_source
            && self.cal_limit <= CAL_SOURCE_LIMIT
            && self.cal_limit.is_multiple_of(4)
            && self.cal_base == CAL_EXEC_START
            && self.cal_end == CAL_EXEC_START + (self.cal_limit - self.cal_source)
            && self.cal_end <= START
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Bounds,
    Handoff(Refusal),
    Busy,
    Readback,
    Restore,
}

pub trait Probe: ReadRegisters {
    fn quiescent(&mut self) -> bool;
    fn read_word(&mut self, address: u32) -> u32;
    fn write_word(&mut self, address: u32, value: u32);
    fn synchronize(&mut self);
}

/// Check bounds and the settled idle fabric before any probe access.
/// The caller serializes clock/reset changes and exclusively owns the arena.
/// This probes ordinary SRAM decoding, including bank/page mirrors and
/// single low address-line faults. It is not a destructive memory test.
#[inline(never)]
pub fn prove(io: &mut impl Probe, bounds: Bounds) -> Result<(), Failure> {
    if !bounds.valid() {
        return Err(Failure::Bounds);
    }
    idle(io)?;
    if !io.quiescent() {
        return Err(Failure::Busy);
    }
    io.synchronize();
    // The first/last word in every page tests both ends of each allocation
    // and all gated 32 KiB blocks. Every other page is a read-only witness.
    for lane in [0, PAGE - 4] {
        for address in (START + lane..END).step_by(PAGE as usize) {
            check_word(io, address, page_witnesses(lane))?;
        }
    }
    // Walk the low word-address bits in each page, including the PEQ tail.
    // A collapsed bit changes a neighbor when word zero is toggled.
    for base in (START..END).step_by(PAGE as usize) {
        check_word(io, base, (2..12).map(|bit| base + (1 << bit)))?;
    }
    idle(io)
}

fn idle(io: &mut impl ReadRegisters) -> Result<(), Failure> {
    let handoff = Handoff::capture(io);
    handoff.validate().map_err(Failure::Handoff)?;
    if handoff.resets[1] & 2 != 0 {
        return Err(Failure::Handoff(Refusal::MemoryPathGatedOrReset));
    }
    if io.read_register(CLKSEL1) != 0x0100 {
        return Err(Failure::Handoff(Refusal::ClockProfile));
    }
    Ok(())
}

fn page_witnesses(lane: u32) -> impl Iterator<Item = u32> + Clone {
    (0..WITNESSES).map(move |page| {
        if page < HIGH_PAGES {
            HIGH_START + page as u32 * PAGE + lane
        } else {
            COMPANION_START + (page - HIGH_PAGES) as u32 * PAGE + lane
        }
    })
}

fn check_word(
    io: &mut impl Probe,
    address: u32,
    witnesses: impl Iterator<Item = u32> + Clone,
) -> Result<(), Failure> {
    let mut original = [0; WITNESSES];
    let others = witnesses.filter(|&other| other != address);
    let saved = io.read_word(address);
    for (slot, other) in original.iter_mut().zip(others.clone()) {
        *slot = io.read_word(other);
    }
    let witness_matches = |io: &mut _| {
        original
            .iter()
            .zip(others.clone())
            .all(|(&value, other)| Probe::read_word(io, other) == value)
    };

    io.write_word(address, !saved);
    io.synchronize();
    let readback = io.read_word(address) == !saved && witness_matches(io);
    io.write_word(address, saved);
    io.synchronize();
    if io.read_word(address) != saved || !witness_matches(io) {
        Err(Failure::Restore)
    } else if !readback {
        Err(Failure::Readback)
    } else {
        Ok(())
    }
}
