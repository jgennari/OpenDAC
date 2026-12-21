//! CS43131 PCM digital attenuation and muted bench staging.

use super::{ADDRESS, POWER, Transfer, selector, shutdown::Io, write_packet};

const PCM_VOLUME_B: u32 = 0x090001;
const PCM_VOLUME_A: u32 = 0x090002;
const PCM_CONTROL: u32 = 0x090003;
const PCM_MUTE: u8 = 0x03;
const PDN_HP: u8 = 0x10;

/// One PCM channel's volume field (CS43131 DS1155F2, p. 128).
/// Codes 0x00 through 0xfe apply 0 through 127 dB of attenuation in 0.5 dB steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attenuation(u8);

impl Attenuation {
    /// The dedicated digital mute code in the volume field.
    pub const MUTE: Self = Self(0xff);

    /// Encode an attenuation magnitude in half-dB steps. The largest is 254.
    pub const fn from_half_db_steps(steps: u8) -> Option<Self> {
        if steps == Self::MUTE.0 {
            return None;
        }
        Some(Self(steps))
    }

    pub const fn from_register(value: u8) -> Self {
        Self(value)
    }

    pub const fn register_value(self) -> u8 {
        self.0
    }

    /// Decode the attenuation magnitude. Digital mute returns `None`.
    pub const fn half_db_steps(self) -> Option<u8> {
        if self.0 == Self::MUTE.0 {
            return None;
        }
        Some(self.0)
    }
}

/// Volume fields by codec PCM channel, before any channel routing or swapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StereoAttenuation {
    pub channel_a: Attenuation,
    pub channel_b: Attenuation,
}

impl StereoAttenuation {
    pub const fn matched(attenuation: Attenuation) -> Self {
        Self {
            channel_a: attenuation,
            channel_b: attenuation,
        }
    }

    fn registers(self) -> [(u32, u8); 2] {
        [
            (PCM_VOLUME_B, self.channel_b.register_value()),
            (PCM_VOLUME_A, self.channel_a.register_value()),
        ]
    }
}

/// −60 dB is 120 half-dB attenuation steps (0x78).
pub const BENCH_VOLUME: u8 = 0x78;

/// Loudest legacy player setting (−18 dB).
pub const PLAYER_LOUDEST: u8 = 0x24;

// The private bench curve compensates for the former 12.04 dB of PCM attenuation.
pub const IRQ_PLAYER_OFFSET: u8 = 25;
pub const IRQ_PLAYER_QUIETEST: u8 = BENCH_VOLUME + IRQ_PLAYER_OFFSET;
#[cfg(feature = "bench-gain")]
pub const BENCH_IRQ_PLAYER_LOUDEST: u8 = PLAYER_LOUDEST + IRQ_PLAYER_OFFSET;

/// Map the effective volume percentage to matched PCM attenuation.
/// Zero mutes. Nonzero percentages are evenly spaced in dB from −60 to
/// −18 dB and rounded to the nearest half-dB register step.
pub fn player_attenuation(percent: u8) -> Option<u8> {
    attenuation(percent, BENCH_VOLUME, PLAYER_LOUDEST)
}

/// Map the IRQ player's wheel from code 145 at 1% to code 0 at 100%.
/// The private bench build retains the offset legacy curve.
#[cfg(feature = "audio-engine-output-irq")]
pub fn irq_player_attenuation(percent: u8) -> Option<u8> {
    #[cfg(feature = "bench-gain")]
    return player_attenuation(percent).map(|code| code + IRQ_PLAYER_OFFSET);
    #[cfg(not(feature = "bench-gain"))]
    attenuation(percent, IRQ_PLAYER_QUIETEST, 0)
}

fn attenuation(percent: u8, quietest: u8, loudest: u8) -> Option<u8> {
    let position = u16::from(percent.min(100).checked_sub(1)?);
    let span = u16::from(quietest - loudest);
    Some(quietest - ((position * span + 49) / 99) as u8)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error<E> {
    Bus {
        transfer: Transfer,
        source: E,
    },
    RegisterMismatch {
        register: u32,
        mask: u8,
        expected: u8,
        actual: u8,
    },
}

/// Stage matched bench attenuation with both manual PCM mutes and PDN_HP asserted.
/// Requires exclusive codec access. An attempted volume write can leave
/// partially staged levels even when the bus reports a failure. Success
/// verifies both volume bytes and rechecks PCM mute and HP power-down.
pub fn stage<I: Io>(io: &mut I) -> Result<(), Error<I::Error>> {
    check(io, PCM_CONTROL, PCM_MUTE, PCM_MUTE)?;
    check(io, POWER, PDN_HP, PDN_HP)?;

    let volumes = StereoAttenuation::matched(Attenuation::from_register(BENCH_VOLUME));
    for (register, value) in volumes.registers() {
        let bytes = write_packet(register, value);
        io.write(ADDRESS, &bytes).map_err(|source| Error::Bus {
            transfer: Transfer::Write(bytes),
            source,
        })?;
    }
    for (register, value) in volumes.registers() {
        check(io, register, 0xff, value)?;
    }
    check(io, PCM_CONTROL, PCM_MUTE, PCM_MUTE)?;
    check(io, POWER, PDN_HP, PDN_HP)
}

fn check<I: Io>(io: &mut I, register: u32, mask: u8, expected: u8) -> Result<(), Error<I::Error>> {
    let bytes = selector(register);
    io.write(ADDRESS, &bytes).map_err(|source| Error::Bus {
        transfer: Transfer::Select(bytes),
        source,
    })?;
    let actual = io.read_one(ADDRESS).map_err(|source| Error::Bus {
        transfer: Transfer::ReadOne,
        source,
    })?;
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

#[cfg(test)]
mod tests;
