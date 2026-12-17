//! Muted CS43131 headphone startup with an externally powered VCP_FILT pair.

use super::{ADDRESS, POWER, Transfer, gain::BENCH_VOLUME, selector, shutdown::Io, write_packet};

const PCM_CONTROL: u32 = 0x090003;
const PCM_MUTE: u8 = 0x03;
const HP_CONTROL: u32 = 0x080000;
// Require 0.5 V or 1 V full scale, with +1 dB and analog bypass disabled.
const HP_GAIN_AND_BYPASS_MASK: u8 = 0x2d;
const CLASS_H: u32 = 0x0b0000;
const EXTERNAL_HV: u8 = 0x03;
const PDN_HP: u8 = 0x10;
const PDN_DSD: u8 = 0x20;
const PDN_ASP: u8 = 0x40;
const PDN_XSP: u8 = 0x80;
const STATUS_1: u32 = 0x0f0000;
const CLOCK_ERRORS: u8 = 0x0a;
const SETTLE_US: u32 = 12_000;

/// Independent observations for the already prepared PCM path. The caller
/// keeps codec clocks, supplies, and isolation valid through startup and shutdown.
/// Both verification calls must return within a backend-defined bound.
pub trait Verify: Io {
    /// Confirm that the selected system clock and PCM ASP clocks are running
    /// and valid for the configured PCM stream. Return an error if unverified.
    fn verify_pcm_clocks(&mut self) -> Result<(), Self::Error>;

    /// Confirm the DS1155F2 §4.3.4 external supply sequence was completed
    /// (rails initially high impedance and enabled at least 8 ms after the
    /// acknowledged mode write), both supplies are now within ±5% of their
    /// respective +3.0 V and −3.0 V targets, VP is at least 3.3 V, and
    /// any connected load is at least 600 Ω. Return an error if unverified.
    fn verify_external_supplies(&mut self) -> Result<(), Self::Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error<E> {
    Isolation(E),
    Clocks(E),
    ExternalSupplies(E),
    Bus {
        transfer: Transfer,
        source: E,
    },
    Wait {
        minimum_us: u32,
        source: E,
    },
    RegisterMismatch {
        register: u32,
        mask: u8,
        expected: u8,
        actual: u8,
    },
    ClockFault(u8),
}

/// Phase in which startup stopped. The failed operation may have taken effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Preflight,
    PopFreeSetup,
    HeadphonePowerUp,
    RestoreDefaults,
    FinalChecks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure<E> {
    pub phase: Phase,
    pub error: Error<E>,
}

/// Power up the headphone amplifier from an already active, muted PCM ASP
/// path with HP, DSD and XSP powered down. The caller owns the codec and its
/// read-to-clear status exclusively. Success leaves both PCM mutes set and
/// the power state ready for [super::shutdown::Shutdown::run].
///
/// A failure stops the sequence immediately. The last operation may have
/// partially applied, so confirm the device state independently before retrying.
pub fn start<I: Verify>(io: &mut I) -> Result<(), Error<I::Error>> {
    start_with_report(io).map_err(|failure| failure.error)
}

/// Like [start], with the failed phase for recovery diagnostics. Keep output
/// isolation engaged and independently establish codec state after a failure.
pub fn start_with_report<I: Verify>(io: &mut I) -> Result<(), Failure<I::Error>> {
    let mut phase = Phase::Preflight;
    start_sequence(io, &mut phase).map_err(|error| Failure { phase, error })
}

fn start_sequence<I: Verify>(io: &mut I, phase: &mut Phase) -> Result<(), Error<I::Error>> {
    io.verify_output_isolated().map_err(Error::Isolation)?;
    io.verify_pcm_clocks().map_err(Error::Clocks)?;

    check(io, 0x010000, 0xff, 0x43)?;
    check(io, 0x010001, 0xff, 0x13)?;
    check(io, 0x010002, 0xf0, 0x10)?;
    check(io, CLASS_H, EXTERNAL_HV, EXTERNAL_HV)?;
    check(io, PCM_CONTROL, PCM_MUTE, PCM_MUTE)?;
    check(io, HP_CONTROL, HP_GAIN_AND_BYPASS_MASK, 0)?;
    check(io, 0x090001, 0xff, BENCH_VOLUME)?;
    check(io, 0x090002, 0xff, BENCH_VOLUME)?;
    let power = read(io, POWER)?;
    check_value(
        POWER,
        PDN_HP | PDN_DSD | PDN_ASP | PDN_XSP,
        PDN_HP | PDN_DSD | PDN_XSP,
        power,
    )?;
    io.verify_external_supplies()
        .map_err(Error::ExternalSupplies)?;
    check_status(io)?;

    // DS1155F2 Example 5-5. ASP power-up is already satisfied at entry.
    // The temporary vendor settings have an ACK requirement.
    *phase = Phase::PopFreeSetup;
    write(io, 0x010010, 0x99)?;
    write(io, 0x080032, 0x20)?;
    check(io, PCM_CONTROL, PCM_MUTE, PCM_MUTE)?;
    check(io, POWER, 0xff, power)?;

    *phase = Phase::HeadphonePowerUp;
    let hp_up = power & !PDN_HP;
    write(io, POWER, hp_up)?;
    check(io, POWER, 0xff, hp_up)?;
    io.wait_us(SETTLE_US).map_err(|source| Error::Wait {
        minimum_us: SETTLE_US,
        source,
    })?;
    *phase = Phase::RestoreDefaults;
    write(io, 0x080032, 0)?;
    write(io, 0x010010, 0)?;

    *phase = Phase::FinalChecks;
    check(io, POWER, 0xff, hp_up)?;
    check(io, PCM_CONTROL, PCM_MUTE, PCM_MUTE)?;
    check_status(io)
}

fn check_status<I: Io>(io: &mut I) -> Result<(), Error<I::Error>> {
    let status = read(io, STATUS_1)?;
    if status & CLOCK_ERRORS != 0 {
        return Err(Error::ClockFault(status));
    }
    Ok(())
}

fn check<I: Io>(io: &mut I, register: u32, mask: u8, expected: u8) -> Result<(), Error<I::Error>> {
    check_value(register, mask, expected, read(io, register)?)
}

fn check_value<E>(register: u32, mask: u8, expected: u8, actual: u8) -> Result<(), Error<E>> {
    if actual & mask != expected {
        return Err(Error::RegisterMismatch {
            register,
            mask,
            expected,
            actual,
        });
    }
    Ok(())
}

fn read<I: Io>(io: &mut I, register: u32) -> Result<u8, Error<I::Error>> {
    let bytes = selector(register);
    io.write(ADDRESS, &bytes).map_err(|source| Error::Bus {
        transfer: Transfer::Select(bytes),
        source,
    })?;
    io.read_one(ADDRESS).map_err(|source| Error::Bus {
        transfer: Transfer::ReadOne,
        source,
    })
}

fn write<I: Io>(io: &mut I, register: u32, value: u8) -> Result<(), Error<I::Error>> {
    let bytes = write_packet(register, value);
    io.write(ADDRESS, &bytes).map_err(|source| Error::Bus {
        transfer: Transfer::Write(bytes),
        source,
    })
}

#[cfg(test)]
mod tests;
