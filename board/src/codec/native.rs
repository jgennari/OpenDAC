//! Opt-in native-rate PCM format and stopped I²S1 clock setup for the Nano.

use super::{ADDRESS, FORMAT, POWER, receiver::Error, selector, shutdown::Io, write_packet};
use crate::{clocks::playback::Rate, panel_bus::Registers};

const SOURCE: u32 = 0x010006;
const SAMPLE_RATE: u32 = 0x01000b;
const PCM_CONTROL: u32 = 0x090003;

const CRU: u32 = 0x4018_0000;
const CLKSEL3: u32 = CRU + 0x20;
const FRACDIV1: u32 = CRU + 0x54;
const CLKGATE1: u32 = CRU + 0x84;
const CLKGATE8: u32 = CRU + 0xa0;
const SOFTRST0: u32 = CRU + 0xc0;
const CLOCK_SELECT_MASK: u32 = 0x937f;
const CLOCK_ROUTE_MASK: u32 = 0x0300;
const FRACTIONAL_ROUTE: u32 = 0x0100;
const CLOCK_GATE_MASK: u32 = 0xf;
const MCLK_GATED: u32 = 4;

const I2S1: u32 = 0x4003_0000;
const TXCR: u32 = I2S1;
const CKR: u32 = I2S1 + 0x08;
const FIFOLR: u32 = I2S1 + 0x0c;
const DMACR: u32 = I2S1 + 0x10;
const XFER: u32 = I2S1 + 0x1c;
const CLR: u32 = I2S1 + 0x20;

/// Stereo signed 24-bit source samples in two 32-bit I²S words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Hz44100,
    Hz48000,
    Hz88200,
    Hz96000,
}

impl Format {
    pub const fn from_hz(hz: u32) -> Option<Self> {
        match hz {
            44_100 => Some(Self::Hz44100),
            48_000 => Some(Self::Hz48000),
            88_200 => Some(Self::Hz88200),
            96_000 => Some(Self::Hz96000),
            _ => None,
        }
    }

    pub const fn sample_rate(self) -> u32 {
        match self {
            Self::Hz44100 => 44_100,
            Self::Hz48000 => 48_000,
            Self::Hz88200 => 88_200,
            Self::Hz96000 => 96_000,
        }
    }

    pub const fn bit_clock(self) -> u32 {
        self.sample_rate() * 64
    }

    /// Divide the family clock by four at base rate and two at double rate.
    /// Both TX and RX use 64 bit clocks per stereo frame.
    pub const fn i2s_ckr(self) -> u32 {
        if self.sample_rate() <= 48_000 {
            0x0003_3f3f
        } else {
            0x0001_3f3f
        }
    }

    /// CLKSEL3 and FRACDIV1 fields for the APLL fractional route.
    pub const fn i2s_clock_words(self, parent: Rate) -> (u32, u32) {
        let fraction = match self {
            // 48 MHz × 147/625 = 11.2896 MHz before CKR.
            Self::Hz44100 | Self::Hz88200 => (147 << 16) | 625,
            // 48 MHz × 32/125 = 12.288 MHz before CKR.
            Self::Hz48000 | Self::Hz96000 => (32 << 16) | 125,
        };
        (
            FRACTIONAL_ROUTE | parent.i2s1_divider_field() as u32,
            fraction,
        )
    }

    /// Use after the existing crystal-ready/clock-switch sequence and before
    /// enabling the ASP. The caller retains exclusive control of the codec,
    /// verifies rails/part identity and keeps PCM muted and isolated.
    /// Any failure requires the caller's receiver recovery path.
    pub fn configure_codec<I: Io>(self, io: &mut I) -> Result<(), Error<I::Error>> {
        io.verify_output_isolated().map_err(Error::Io)?;
        check(io, POWER, 0xf6)?;
        check(io, PCM_CONTROL, 0xab)?;
        check(io, SOURCE, 4)?;

        // DS1155F2 Table 4-6, existing 22.5792 MHz direct XTAL and 64 SCLKs
        // per frame. External BCLK remains the clock in ASP slave mode.
        let (numerator, denominator, rate) = match self {
            Self::Hz44100 => (1, 8, 1),
            Self::Hz48000 => (20, 147, 2),
            Self::Hz88200 => (1, 4, 3),
            Self::Hz96000 => (40, 147, 4),
        };
        for &(register, value) in FORMAT {
            let value = match register {
                0x040010 => numerator,
                0x040012 => denominator,
                _ => value,
            };
            set(io, register, value)?;
        }
        set(io, SAMPLE_RATE, rate)?;
        check(io, PCM_CONTROL, 0xab)?;
        check(io, POWER, 0xf6)
    }

    /// Configure I²S1 from the known nominal 48 MHz loader APLL, with the
    /// MCLK output gated. Requires an exclusive quiet window with audio pads
    /// disconnected, the codec muted and HP powered down. The caller owns
    /// pads, DMA, clock policy, codec lifecycle and all subsequent TX service.
    pub fn configure_i2s<R: Registers>(self, io: &mut R) -> Result<ClockRestore, ClockError> {
        self.configure_i2s_for_rate(io, Rate::Idle)
    }

    /// Configure the stopped I²S1 route under the explicitly selected APLL
    /// profile. Use the same quiet window as `configure_i2s` and keep the
    /// verified parent profile stable until after restoring the route.
    pub fn configure_i2s_for_rate<R: Registers>(
        self,
        io: &mut R,
        parent: Rate,
    ) -> Result<ClockRestore, ClockError> {
        check_parent(io, parent)?;
        check_idle(io)?;

        let saved = ClockRestore::read(io, parent);
        let (select, fraction) = self.i2s_clock_words(parent);
        let native = ClockRestore {
            parent,
            select,
            fraction,
            gates: MCLK_GATED,
            tx: 0x401f,
            clock: self.i2s_ckr(),
        };

        if !native.apply(io) {
            saved.restore(io).map_err(|_| ClockError::Restore)?;
            return Err(ClockError::Readback);
        }
        Ok(saved)
    }
}

/// Preserve the existing PCM16 feeder's quarter-scale output. Given a
/// sign-extended PCM24 sample, keep all 24 significant bits in bits 29:6
/// (with sign extension above). Clip out-of-range mixer output first.
pub fn pack_pcm24(sample: i32) -> u32 {
    (sample.clamp(-0x80_0000, 0x7f_ffff) << 6) as u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockError {
    ParentClock,
    Inaccessible,
    Busy,
    Readback,
    Restore,
}

/// Saved I²S1 configuration. Restore explicitly after verified codec
/// shutdown, TX/RX stop, disabled DMA, empty FIFOs and disconnecting pads.
#[must_use = "retain the previous clock settings for verified teardown"]
#[derive(Debug, PartialEq, Eq)]
pub struct ClockRestore {
    parent: Rate,
    select: u32,
    fraction: u32,
    gates: u32,
    tx: u32,
    clock: u32,
}

impl ClockRestore {
    fn read<R: Registers>(io: &mut R, parent: Rate) -> Self {
        Self {
            parent,
            select: io.read(CLKSEL3) & CLOCK_SELECT_MASK,
            fraction: io.read(FRACDIV1),
            gates: io.read(CLKGATE1) & CLOCK_GATE_MASK,
            tx: io.read(TXCR),
            clock: io.read(CKR),
        }
    }

    /// Restore under the same APLL profile used at setup.
    pub fn restore<R: Registers>(&self, io: &mut R) -> Result<(), ClockError> {
        check_parent(io, self.parent)?;
        check_idle(io)?;
        if !self.apply(io) {
            return Err(ClockError::Restore);
        }
        Ok(())
    }

    fn apply<R: Registers>(&self, io: &mut R) -> bool {
        // Keep pad MCLK gated and park the mux on the 12 MHz bypass.
        let bypass = 0x0200 | u32::from(self.parent.i2s1_divider_field());
        masked_write(io, CLKGATE1, CLOCK_GATE_MASK, MCLK_GATED | 2);
        if io.read(CLKGATE1) & CLOCK_GATE_MASK != MCLK_GATED | 2 {
            return false;
        }
        masked_write(io, CLKSEL3, CLOCK_SELECT_MASK, bypass);
        if io.read(CLKSEL3) & CLOCK_SELECT_MASK != bypass {
            return false;
        }
        let fractional = self.select & CLOCK_ROUTE_MASK == FRACTIONAL_ROUTE;
        let staged = if !fractional {
            self.fraction
        } else if self.fraction != 0 && self.fraction & 0x8000_8000 == 0 {
            self.fraction << 1
        } else {
            // A saved divider word may have fields too wide to double.
            self.fraction ^ (1 << 16)
        };
        io.write(FRACDIV1, staged);
        if io.read(FRACDIV1) != staged {
            return false;
        }
        masked_write(io, CLKGATE1, CLOCK_GATE_MASK, MCLK_GATED);
        if io.read(CLKGATE1) & CLOCK_GATE_MASK != MCLK_GATED {
            return false;
        }
        io.write(CKR, self.clock);
        io.write(TXCR, self.tx);
        masked_write(io, CLKSEL3, CLOCK_SELECT_MASK, self.select);
        // FRACDIV1 readback changes even on bypass. The divider latches a
        // changed word with the fractional mux selected and source running.
        if fractional {
            if io.read(CLKSEL3) & CLOCK_SELECT_MASK != self.select {
                return false;
            }
            io.write(FRACDIV1, self.fraction);
            if io.read(FRACDIV1) != self.fraction {
                return false;
            }
        }
        if self.gates != MCLK_GATED {
            masked_write(io, CLKGATE1, CLOCK_GATE_MASK, self.gates);
        }
        Self::read(io, self.parent) == *self
    }
}

fn check_parent<R: Registers>(io: &mut R, parent: Rate) -> Result<(), ClockError> {
    // Match the settled profiles accepted by clocks::playback. APLL_CON1
    // includes the lock bit, and MODE checks both normal mode and OSC_DIV.
    let (apll1, core_select) = match parent {
        Rate::Idle => (0x9501, 0x0330),
        Rate::Playback => (0x9441, 0x0333),
    };
    if io.read(CRU) as u16 != 0x4020
        || io.read(CRU + 4) as u16 != apll1
        || io.read(CRU + 8) != 1
        || io.read(CRU + 0x10) as u16 & 0x3f01 != 1
        || io.read(CRU + 0x14) as u16 != core_select
        || io.read(CRU + 0x18) as u16 != 0x0100
    {
        return Err(ClockError::ParentClock);
    }
    Ok(())
}

fn check_idle<R: Registers>(io: &mut R) -> Result<(), ClockError> {
    // Check the peripheral bus gate and module reset before accessing I²S1.
    if io.read(CLKGATE8) & (1 << 2) != 0 || io.read(SOFTRST0) & (1 << 4) != 0 {
        return Err(ClockError::Inaccessible);
    }
    if io.read(XFER) & 7 != 0
        || io.read(CLR) & 3 != 0
        || io.read(FIFOLR) & 0x3f00_003f != 0
        || io.read(DMACR) & 0x0100_0100 != 0
    {
        return Err(ClockError::Busy);
    }
    Ok(())
}

fn masked_write<R: Registers>(io: &mut R, register: u32, mask: u32, value: u32) {
    io.write(register, (mask << 16) | (value & mask));
}

fn check<I: Io>(io: &mut I, register: u32, expected: u8) -> Result<(), Error<I::Error>> {
    io.write(ADDRESS, &selector(register)).map_err(Error::Io)?;
    let actual = io.read_one(ADDRESS).map_err(Error::Io)?;
    if actual != expected {
        return Err(Error::Mismatch(register, actual));
    }
    Ok(())
}

fn set<I: Io>(io: &mut I, register: u32, value: u8) -> Result<(), Error<I::Error>> {
    io.write(ADDRESS, &write_packet(register, value))
        .map_err(Error::Io)?;
    check(io, register, value)
}
