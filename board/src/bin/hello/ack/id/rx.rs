//! CS43131 muted slave receiver and the opt-in bench extension.
#[cfg(feature = "live-amp")]
#[path = "rx/amp.rs"]
pub(super) mod amp;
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
#[cfg(feature = "live-stage")]
const CLASS_H: u32 = 0x0b0000;
#[cfg(feature = "live-stage")]
const HEADPHONE: u32 = 0x080000;
#[cfg(feature = "live-stage")]
const MODE_FAULT: u8 = 38;

fn get(reg: u32) -> Result<u8, u8> {
    register((reg >> 16) as u8, reg as u8)
}

fn put(reg: u32, value: u8) -> Result<(), u8> {
    write_register::<false>(reg, value)
}

fn write_register<const TX: bool>(reg: u32, value: u8) -> Result<(), u8> {
    transaction::<TX, _>(|| {
        for byte in [WRITE_ADDRESS, (reg >> 16) as u8, 0, reg as u8, 1, value] {
            write_byte::<TX>(byte)?;
        }
        Ok(())
    })
}

fn checked(reg: u32, value: u8, fault: u8) -> Result<(), u8> {
    let result = put(reg, value);
    if reg == SOURCE {
        // DS1155F2 Table 3-21 note 6: no transaction for 150 us after
        // STOP, even if the final bus release check failed. 171 us at 48 MHz.
        for _ in 0..32 {
            delay();
        }
    }
    result?;
    if get(reg)? != value {
        return Err(fault);
    }
    Ok(())
}

#[cfg(all(feature = "live-gain", not(feature = "live-amp")))]
pub(super) fn stage_volume(b: u8, a: u8) -> Result<(), u8> {
    put(0x090001, b)?;
    put(0x090002, a)?;
    if get(0x090001)? != b || get(0x090002)? != a || get(MUTE)? != 0xab || get(POWER)? != 0xfe {
        return Err(37);
    }
    Ok(())
}

/// Stock mode and low gain readback only. No external enable or HP power
/// transition. On error the caller releases the wake pins and latches failure.
#[cfg(feature = "live-stage")]
pub(super) fn stage_mode() -> Result<(), u8> {
    if get(POWER)? != 0xfe || get(MUTE)? != 0xab || get(CLASS_H)? != 0x1e || get(HEADPHONE)? != 0x30
    {
        return Err(MODE_FAULT);
    }
    checked(CLASS_H, 0x1f, MODE_FAULT)?;
    // GPIO1.4 remains driven low throughout. Allow >8 ms at 48 MHz.
    for _ in 0..2048 {
        delay();
    }
    if get(POWER)? != 0xfe || get(MUTE)? != 0xab || get(CLASS_H)? != 0x1f {
        return Err(MODE_FAULT);
    }
    checked(HEADPHONE, 0x10, MODE_FAULT)?;
    if get(POWER)? != 0xfe || get(MUTE)? != 0xab {
        return Err(MODE_FAULT);
    }
    Ok(())
}

#[cfg(feature = "live-rail")]
pub(super) fn check_rail() -> Result<(), u8> {
    checked(CLASS_H, 0x1f, MODE_FAULT)?;
    if get(POWER)? != 0xfe || get(MUTE)? != 0xab || get(CLASS_H)? != 0x1f || get(HEADPHONE)? != 0x10
    {
        return Err(MODE_FAULT);
    }
    Ok(())
}

fn prepare_receiver() -> Result<(), u8> {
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

fn configure() -> Result<(), u8> {
    for &(reg, value) in echolab_board::codec::FORMAT {
        checked(reg, value, 23)?;
    }
    checked(0x01000b, 2, 23)?;
    checked(PAD, 2, 23)?;
    checked(MASK2, 0, 23)?;
    if get(MUTE)? != 0xab || get(POWER)? != 0xf6 {
        return Err(24);
    }
    get(IRQ2)?;
    Ok(())
}

fn power_asp() -> Result<u8, u8> {
    checked(POWER, 0xb6, 25)?;
    get(IRQ2)
}

fn capture(#[cfg(feature = "live-sustain")] poll: super::super::Poll<'_>) -> Result<[u8; 4], u8> {
    prepare_receiver()?;
    let before = power_asp()?;
    let mut flags = route::with_tx(|| {
        // IRQ2 clears on read. Isolate transition flags from the steady window.
        let first = sample_register::<true>(15, 1)?;
        route::muted_burst(
            #[cfg(feature = "live-sustain")]
            poll,
        )?;
        let steady = sample_register::<true>(15, 1)?;
        Ok([before, first, steady, 0])
    })?;
    for _ in 0..256 {
        delay();
    }
    flags[3] = get(IRQ2)?;
    Ok(flags)
}

pub(super) fn run(
    #[cfg(feature = "live-sustain")] poll: super::super::Poll<'_>,
) -> Result<[u8; 4], u8> {
    preflight()?;
    let result = capture(
        #[cfg(feature = "live-sustain")]
        poll,
    );
    finish_receiver(checked(POWER, 0xf6, 26).is_ok(), false)?;
    result
}

fn preflight() -> Result<(), u8> {
    if get(SOURCE)? != 6 || get(MASK1)? != 255 || get(MASK2)? != 248 || get(PAD)? != 3 {
        return Err(22);
    }
    Ok(())
}

fn finish_receiver(asp_down: bool, require_asp_down: bool) -> Result<(), u8> {
    // Never change pad or system clock settings while the port may be up.
    let mut ok = asp_down;
    if asp_down {
        ok &= checked(PAD, 3, 26).is_ok();
    }
    ok &= put(MASK2, 0xf8).is_ok();
    if (!require_asp_down || asp_down) && checked(SOURCE, 6, 26).is_ok() {
        ok &= checked(POWER, 0xfe, 26).is_ok();
    } else {
        ok = false;
    }
    ok &= put(MASK1, 255).is_ok();
    ok &= get(MUTE) == Ok(0xab);
    if ok { Ok(()) } else { Err(26) }
}
