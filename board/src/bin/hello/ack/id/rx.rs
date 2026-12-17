//! CS43131 slave receiver. All power states keep PDN_HP asserted.
use super::super::route;
use super::{WRITE_ADDRESS, delay, register, sample_register, transaction, write_byte};

const POWER: u32 = 0x020000;
const SOURCE: u32 = 0x010006;
const PAD: u32 = 0x01000d;
const MASK1: u32 = 0x0f0010;
const MASK2: u32 = 0x0f0011;
const IRQ1: u32 = 0x0f0000;
const IRQ2: u32 = 0x0f0001;
const MUTE: u32 = 0x090003;

fn get(reg: u32) -> Result<u8, u8> {
    register((reg >> 16) as u8, reg as u8)
}

fn put(reg: u32, value: u8) -> Result<(), u8> {
    transaction::<false, _>(|| {
        for byte in [WRITE_ADDRESS, (reg >> 16) as u8, 0, reg as u8, 1, value] {
            write_byte::<false>(byte)?;
        }
        Ok(())
    })
}

fn checked(reg: u32, value: u8, fault: u8) -> Result<(), u8> {
    put(reg, value)?;
    if get(reg)? != value {
        return Err(fault);
    }
    Ok(())
}

fn capture() -> Result<[u8; 4], u8> {
    get(IRQ1)?;
    put(MASK1, 0xe7)?;
    put(0x020052, 2)?;
    put(POWER, 0xf6)?;
    for _ in 0..128 {
        let irq = get(IRQ1)?;
        if irq & 8 != 0 {
            return Err(15);
        }
        if irq & 16 != 0 {
            checked(SOURCE, 4, 15)?;
            if get(POWER)? != 0xf6 {
                return Err(15);
            }
            return configure();
        }
    }
    Err(15)
}

fn configure() -> Result<[u8; 4], u8> {
    for &(reg, value) in echolab_board::codec::FORMAT {
        // Positive control for the receiver. Expect 40 clocks per phase
        // while the unchanged transmitter sends 32. Never use for playback.
        let expected = match reg {
            0x040014 => 39,
            0x040016 => 79,
            _ => value,
        };
        checked(reg, expected, 23)?;
    }
    checked(0x01000b, 2, 23)?;
    checked(PAD, 2, 23)?;
    checked(MASK2, 0, 23)?;
    if get(MUTE)? != 0xab || get(POWER)? != 0xf6 {
        return Err(24);
    }
    get(IRQ2)?;
    checked(POWER, 0xb6, 25)?;
    let before = get(IRQ2)?;
    let mut flags = route::with_tx(|| {
        // IRQ2 clears on read. Isolate transition flags from the steady window.
        let first = sample_register::<true>(15, 1)?;
        let steady = sample_register::<true>(15, 1)?;
        Ok([before, first, steady, 0])
    })?;
    for _ in 0..256 {
        delay();
    }
    flags[3] = get(IRQ2)?;
    Ok(flags)
}

pub(super) fn run() -> Result<[u8; 4], u8> {
    if get(SOURCE)? != 6 || get(MASK1)? != 255 || get(MASK2)? != 248 || get(PAD)? != 3 {
        return Err(22);
    }
    let result = capture();
    // Never change clock drivers while the port may be powered up.
    let mut ok = checked(POWER, 0xf6, 26).is_ok();
    if ok {
        ok &= checked(PAD, 3, 26).is_ok();
    }
    ok &= put(MASK2, 0xf8).is_ok();
    if checked(SOURCE, 6, 26).is_ok() {
        ok &= checked(POWER, 0xfe, 26).is_ok();
    } else {
        ok = false;
    }
    ok &= put(MASK1, 255).is_ok();
    ok &= get(MUTE) == Ok(0xab);
    if !ok {
        return Err(26);
    }
    result
}
