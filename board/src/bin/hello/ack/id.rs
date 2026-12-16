//! Read the three DAC ID registers over the open-drain control bus.
use super::target::{
    CONTENTION, DIRECTION, LINES, NACK, PADS, RELEASE_FAULT, SCL, SDA, WRITE_ADDRESS, check_bus,
    delay, drive_low, raise_clock, read,
};

fn write_byte(byte: u8) -> Result<(), u8> {
    for bit in (0..8).rev() {
        let sda_low = if byte & (1 << bit) == 0 { SDA } else { 0 };
        raise_clock(sda_low)?;
        if sda_low == 0 && read(PADS) & SDA == 0 {
            return Err(CONTENTION);
        }
        drive_low(SCL | sda_low);
    }

    raise_clock(0)?;
    let acknowledged = read(PADS) & SDA == 0;
    drive_low(SCL);
    if acknowledged { Ok(()) } else { Err(NACK) }
}

fn read_byte() -> Result<u8, u8> {
    let mut byte = 0;
    for _ in 0..8 {
        raise_clock(0)?;
        byte = (byte << 1) | u8::from(read(PADS) & SDA != 0);
        drive_low(SCL);
    }

    // Leave SDA released for the master's NACK on the ninth clock.
    raise_clock(0)?;
    if read(PADS) & SDA == 0 {
        return Err(CONTENTION);
    }
    drive_low(SCL);
    Ok(byte)
}

fn stop() -> Result<(), u8> {
    raise_clock(SDA)?;
    drive_low(0);
    delay();
    if read(PADS) & LINES != LINES || read(DIRECTION) & LINES != 0 {
        return Err(RELEASE_FAULT);
    }
    Ok(())
}

fn transaction<T>(transfer: impl FnOnce() -> Result<T, u8>) -> Result<T, u8> {
    check_bus()?;
    drive_low(SDA);
    delay();
    drive_low(LINES);

    let result = match transfer() {
        result @ (Ok(_) | Err(NACK)) => stop().and(result),
        fault => fault,
    };
    if result.is_err() {
        drive_low(0);
    }
    result
}

pub(super) fn read_id() -> Result<[u8; 3], u8> {
    let mut id = [0; 3];
    for (index, byte) in id.iter_mut().enumerate() {
        transaction(|| {
            for value in [WRITE_ADDRESS, 0x01, 0x00, index as u8, 0x01] {
                write_byte(value)?;
            }
            Ok(())
        })?;
        *byte = transaction(|| {
            write_byte(WRITE_ADDRESS | 1)?;
            read_byte()
        })?;
    }
    Ok(id)
}
