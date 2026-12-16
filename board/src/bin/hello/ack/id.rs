//! Fixed DAC transactions over the open-drain control bus.
#[cfg(all(feature = "loadtone", not(feature = "rxproof")))]
#[path = "id/load.rs"]
mod load;
#[cfg(feature = "rxproof")]
#[path = "id/rx.rs"]
mod rx;
use super::target::{
    CONTENTION, DIRECTION, LINES, NACK, PADS, RELEASE_FAULT, SCL, SDA, WRITE_ADDRESS, check_bus,
    delay, drive_low, raise_clock, read,
};

fn clock<const TX: bool>(low: u32) -> Result<(), u8> {
    #[cfg(feature = "rxproof")]
    if TX {
        super::route::service()?;
    }
    raise_clock(low)
}

fn write_byte<const TX: bool>(byte: u8) -> Result<(), u8> {
    for bit in (0..8).rev() {
        let sda_low = if byte & (1 << bit) == 0 { SDA } else { 0 };
        clock::<TX>(sda_low)?;
        if sda_low == 0 && read(PADS) & SDA == 0 {
            return Err(CONTENTION);
        }
        drive_low(SCL | sda_low);
    }

    clock::<TX>(0)?;
    let acknowledged = read(PADS) & SDA == 0;
    drive_low(SCL);
    if acknowledged { Ok(()) } else { Err(NACK) }
}

fn read_byte<const TX: bool>() -> Result<u8, u8> {
    let mut byte = 0;
    for _ in 0..8 {
        clock::<TX>(0)?;
        byte = (byte << 1) | u8::from(read(PADS) & SDA != 0);
        drive_low(SCL);
    }

    // Leave SDA released for the master's NACK on the ninth clock.
    clock::<TX>(0)?;
    if read(PADS) & SDA == 0 {
        return Err(CONTENTION);
    }
    drive_low(SCL);
    Ok(byte)
}

fn stop<const TX: bool>() -> Result<(), u8> {
    clock::<TX>(SDA)?;
    drive_low(0);
    delay();
    let pads = read(PADS);
    let direction = read(DIRECTION);
    if pads & LINES != LINES || direction & LINES != 0 {
        return Err(RELEASE_FAULT);
    }
    Ok(())
}

fn transaction<const TX: bool, T>(transfer: impl FnOnce() -> Result<T, u8>) -> Result<T, u8> {
    #[cfg(feature = "rxproof")]
    if TX {
        super::route::service()?;
    }
    check_bus()?;
    drive_low(SDA);
    delay();
    drive_low(LINES);

    let result = match transfer() {
        result @ (Ok(_) | Err(NACK)) => stop::<TX>().and(result),
        fault => fault,
    };
    if result.is_err() {
        drive_low(0);
    }
    result
}

fn register(page: u8, index: u8) -> Result<u8, u8> {
    sample_register::<false>(page, index)
}

fn sample_register<const TX: bool>(page: u8, index: u8) -> Result<u8, u8> {
    transaction::<TX, _>(|| {
        for value in [WRITE_ADDRESS, page, 0, index, 1] {
            write_byte::<TX>(value)?;
        }
        Ok(())
    })?;
    transaction::<TX, _>(|| {
        write_byte::<TX>(WRITE_ADDRESS | 1)?;
        read_byte::<TX>()
    })
}

pub(super) fn read_registers() -> Result<super::Reading, u8> {
    let id = [register(1, 0)?, register(1, 1)?, register(1, 2)?];
    #[cfg(not(feature = "dacstate"))]
    return Ok(id);
    #[cfg(feature = "dacstate")]
    {
        if id[0] != 0x43 || id[1] != 0x13 || id[2] >> 4 != 1 {
            return Err(10);
        }
        let state = read_state()?;
        #[cfg(not(feature = "dacmute"))]
        return Ok(state);
        #[cfg(feature = "dacmute")]
        mute_once(state)
    }
}

#[cfg(feature = "dacstate")]
fn read_state() -> Result<[u8; 4], u8> {
    // Power, PCM B, PCM A, PCM mute control.
    Ok([
        register(2, 0)?,
        register(9, 1)?,
        register(9, 2)?,
        register(9, 3)?,
    ])
}

#[cfg(feature = "dacmute")]
fn mute_once(state: [u8; 4]) -> Result<[u8; 4], u8> {
    const BASELINE: [u8; 4] = [0xfe, 0x78, 0x78, 0xa8];
    const MUTED: u8 = BASELINE[3] | 0x03;
    if state != BASELINE {
        return Err(11);
    }

    // CS43131 §7.5.5. Only PCM_MUTE_A and PCM_MUTE_B change.
    // Never retry or attempt an unmute, even on ambiguous completion.
    transaction::<false, _>(|| {
        for byte in [WRITE_ADDRESS, 0x09, 0, 3, 1, MUTED] {
            write_byte::<false>(byte)?;
        }
        Ok(())
    })?;
    let after = read_state()?;
    if after != [BASELINE[0], BASELINE[1], BASELINE[2], MUTED] {
        return Err(12);
    }
    #[cfg(feature = "rxproof")]
    return rx::run();
    #[cfg(all(feature = "loadtone", not(feature = "rxproof")))]
    return load::run();
    #[cfg(not(any(feature = "loadtone", feature = "rxproof")))]
    Ok(after)
}
