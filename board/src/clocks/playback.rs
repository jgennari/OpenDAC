//! Experimental Nano APLL clock path with an invariant settled system clock.

const APLL0: u32 = 0x00;
const APLL1: u32 = 0x04;
const APLL2: u32 = 0x08;
const MODE: u32 = 0x10;
const CLKSEL0: u32 = 0x14;
const CLKSEL1: u32 = 0x18;

const NORMAL: u16 = 1;
const OSC_DIV: u16 = 0x3f00;
const CORE_DIVIDERS: u16 = 0x7007;
const POSTDIV2: u16 = 7 << 6;
const LOCK: u16 = 1 << 10;
const LOCK_POLLS: usize = 2_048;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rate {
    /// The observed USB Loader clock configuration.
    Idle,
    /// A 192 MHz APLL and calculation core, with the system core at 48 MHz.
    Playback,
}

impl Rate {
    pub const SYSTEM_HZ: u32 = 48_000_000;
    pub const APB_HZ: u32 = 24_000_000;

    pub const fn apll_hz(self) -> u32 {
        match self {
            Self::Idle => 48_000_000,
            Self::Playback => 192_000_000,
        }
    }

    pub const fn calculation_hz(self) -> u32 {
        self.apll_hz()
    }

    /// CLKSEL3 bits [6:0] to keep the APLL-derived I²S1 fractional input at
    /// 48 MHz. The caller owns source selection, the fraction and audio gating.
    pub const fn i2s1_divider_field(self) -> u16 {
        self.core_select() & 7
    }

    const fn core_select(self) -> u16 {
        match self {
            Self::Idle => 0x0330,
            Self::Playback => 0x0333,
        }
    }

    const fn apll1(self) -> u16 {
        match self {
            Self::Idle => 0x9501,
            Self::Playback => 0x9441,
        }
    }
}

/// Register access relative to the CRU base. Writes are ordered upper-half
/// masked writes. Access and the settling delay must each complete in bounded time.
pub trait Registers {
    fn read(&mut self, offset: u32) -> u32;
    fn write(&mut self, offset: u32, masked: u32);

    /// Wait at least 1,500 24 MHz reference cycles with APLL in slow mode.
    fn wait_for_lock_settling(&mut self);
}

/// Rechecked at a serialized boundary. Hold the same reservation until
/// `set_rate` returns, including the timebase callback.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Boundary {
    /// Output is safe, I²S is stopped and its DMA and FIFO have drained or reset.
    pub audio_stopped: bool,
    /// Card commands, data and completion handling have settled.
    pub storage_idle: bool,
    /// The calculation core has stopped using shared resources and can change speed.
    pub worker_parked: bool,
    /// Other clock consumers and pending deadlines have been checked for the switch.
    pub other_clients_ready: bool,
}

impl Boundary {
    fn ready(self) -> bool {
        self.audio_stopped && self.storage_idle && self.worker_parked && self.other_clients_ready
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    SlowMode,
    CoreDividers,
    PllDivider,
    LockTimeout,
    Readback,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    HandoffMismatch,
    Busy,
    Unknown,
    Clock {
        fault: Fault,
        recovery_fault: Option<Fault>,
    },
    Timing {
        recovery_fault: Option<Fault>,
    },
}

pub struct Controller<R> {
    registers: R,
    confirmed: Option<Rate>,
}

impl<R: Registers> Controller<R> {
    /// Accept only the observed idle handoff. This performs no writes.
    pub fn from_idle(mut registers: R) -> Result<Self, Error> {
        if !matches(&mut registers, Rate::Idle, NORMAL) {
            return Err(Error::HandoffMismatch);
        }
        Ok(Self {
            registers,
            confirmed: Some(Rate::Idle),
        })
    }

    pub fn confirmed(&self) -> Option<Rate> {
        self.confirmed
    }

    /// Enter playback before arming the worker or audio. Restore idle only
    /// after shutdown, including on startup failure and the final track.
    ///
    /// `verify_timing` runs after a switch attempt, also after rollback. It
    /// receives the verified hardware rate, or None if recovery did not verify.
    /// Rebase core-clock timestamps taken across the transition and verify
    /// dependent timing before returning true. The rate is published afterward.
    pub fn set_rate(
        &mut self,
        target: Rate,
        boundary: Boundary,
        mut verify_timing: impl FnMut(Option<Rate>) -> bool,
    ) -> Result<(), Error> {
        let old = self.confirmed.ok_or(Error::Unknown)?;
        if !matches(&mut self.registers, old, NORMAL) {
            self.confirmed = None;
            return Err(Error::Unknown);
        }
        if target == old {
            return Ok(());
        }
        if !boundary.ready() {
            return Err(Error::Busy);
        }

        self.confirmed = None;
        let fault = apply(&mut self.registers, target).err();
        if fault.is_none() && verify_timing(Some(target)) {
            self.confirmed = Some(target);
            return Ok(());
        }

        let recovery_fault = if matches(&mut self.registers, old, NORMAL) {
            None
        } else {
            apply(&mut self.registers, old).err()
        };
        let recovered = recovery_fault.is_none().then_some(old);
        if verify_timing(recovered) {
            self.confirmed = recovered;
        }
        Err(match fault {
            Some(fault) => Error::Clock {
                fault,
                recovery_fault,
            },
            None => Error::Timing { recovery_fault },
        })
    }
}

fn matches(r: &mut impl Registers, rate: Rate, mode: u16) -> bool {
    r.read(MODE) as u16 & (NORMAL | OSC_DIV) == mode
        && r.read(APLL0) as u16 == 0x4020
        && r.read(APLL1) as u16 == rate.apll1()
        && r.read(APLL2) == 1
        && r.read(CLKSEL0) as u16 == rate.core_select()
        && r.read(CLKSEL1) as u16 == 0x0100
}

fn write_field(r: &mut impl Registers, offset: u32, mask: u16, value: u16) -> bool {
    r.write(offset, (u32::from(mask) << 16) | u32::from(value & mask));
    r.read(offset) as u16 & mask == value & mask
}

fn apply(r: &mut impl Registers, rate: Rate) -> Result<(), Fault> {
    if !write_field(r, MODE, NORMAL, 0) || r.read(MODE) as u16 & OSC_DIV != 0 {
        return Err(Fault::SlowMode);
    }
    if !write_field(r, CLKSEL0, CORE_DIVIDERS, rate.core_select()) {
        return Err(Fault::CoreDividers);
    }
    if !write_field(r, APLL1, POSTDIV2, rate.apll1()) {
        return Err(Fault::PllDivider);
    }
    r.wait_for_lock_settling();
    if !(0..LOCK_POLLS).any(|_| r.read(APLL1) as u16 & LOCK != 0) {
        return Err(Fault::LockTimeout);
    }
    if !matches(r, rate, 0) || !write_field(r, MODE, NORMAL, NORMAL) || !matches(r, rate, NORMAL) {
        return Err(Fault::Readback);
    }
    Ok(())
}

#[cfg(all(target_arch = "arm", target_os = "none"))]
pub use hardware::Mmio;

#[cfg(all(target_arch = "arm", target_os = "none"))]
mod hardware;

#[cfg(test)]
mod tests;
