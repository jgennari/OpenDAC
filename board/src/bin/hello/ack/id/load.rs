//! Single channel A load stimulus, CS43131 DS1155F2 example 5-20.
//! The playback output, ASP, and alternative HP input stay down.
use super::{WRITE_ADDRESS, delay, register, transaction, write_byte};

fn put(page: u8, index: u8, value: u8) -> Result<(), u8> {
    transaction::<false, _>(|| {
        for byte in [WRITE_ADDRESS, page, 0, index, 1, value] {
            write_byte::<false>(byte)?;
        }
        Ok(())
    })
}

fn wait_load(bit: u8, limit: u16, fault: u8) -> Result<(), u8> {
    for _ in 0..limit {
        let status = register(15, 3)?;
        if status & 0xf0 != 0 {
            return Err(fault);
        }
        if status & bit != 0 {
            return Ok(());
        }
    }
    Err(fault)
}

// Pack the two documented HP status bits per sample into an error code.
// The display reconstructs the masked register values in chronological order.
fn jack() -> Result<u8, u8> {
    Ok((register(13, 1)? & 0x60) >> 5)
}

fn stimulus() -> Result<[u8; 4], u8> {
    register(15, 3)?;
    put(15, 19, 0)?;
    put(14, 0, 0)?;
    put(14, 0, 0x80)?;
    wait_load(1, 128, 16)?;
    put(14, 0, 0x81)?;
    wait_load(4, 1200, 17)?;
    let lo = register(14, 13)?;
    let hi = register(14, 14)?;
    // Require a plausible passive headphone before issuing the AC trigger.
    if !(8 * 8..=600 * 8).contains(&u16::from_le_bytes([lo, hi])) {
        return Err(18);
    }
    put(14, 3, 0xa8)?;
    put(14, 4, 0)?;
    let late = jack()?;
    if late != 2 {
        return Err(0x90 | late);
    }
    if register(2, 0)? != 0xf6 {
        return Err(21);
    }
    put(14, 0, 0x82)?;
    wait_load(8, 128, 19)?;
    let ac_lo = register(14, 16)?;
    let ac_hi = register(14, 17)?;
    put(14, 0, 0x80)?;
    Ok([lo, hi, ac_lo, ac_hi])
}

fn start(active: &mut bool) -> Result<[u8; 4], u8> {
    put(13, 0, 0xc0)?;
    for _ in 0..2048 {
        delay();
    }
    if register(13, 0)? != 0xc0 {
        return Err(14);
    }
    let early = jack()?;
    register(15, 0)?;
    put(15, 16, 0xe7)?;
    put(2, 82, 2)?;
    put(2, 0, 0xf6)?;
    for _ in 0..128 {
        let irq = register(15, 0)?;
        if irq & 8 != 0 {
            return Err(15);
        }
        if irq & 16 != 0 {
            put(1, 6, 4)?;
            if register(1, 6)? != 4 || register(2, 0)? != 0xf6 {
                return Err(15);
            }
            // Detection must be stable after switching from RCO to XTAL.
            let first = jack()?;
            for _ in 0..2048 {
                delay();
            }
            let second = jack()?;
            if first != 2 || second != 2 {
                return Err(0xc0 | (early << 4) | (first << 2) | second);
            }
            *active = true;
            return stimulus();
        }
    }
    Err(15)
}

pub(super) fn run() -> Result<[u8; 4], u8> {
    if register(8, 0)? & 8 != 0
        || register(14, 0)? != 0
        || register(1, 6)? != 6
        || register(13, 0)? != 4
        || register(15, 16)? != 0xff
        || register(15, 19)? != 0xff
    {
        return Err(13);
    }
    let mut active = false;
    let result = start(&mut active);
    // Even ambiguous writes take the shutdown path. No retries of triggers.
    let mut ok = true;
    if active {
        ok &= put(14, 0, 0).is_ok();
        ok &= wait_load(2, 128, 20).is_ok();
        ok &= put(15, 19, 0xff).is_ok();
    }
    ok &= put(1, 6, 6).is_ok();
    if register(1, 6) == Ok(6) {
        ok &= put(2, 0, 0xfe).is_ok();
    } else {
        ok = false;
    }
    ok &= put(15, 16, 0xff).is_ok();
    ok &= put(13, 0, 4).is_ok();
    ok &= register(2, 0) == Ok(0xfe);
    if !ok {
        return Err(20);
    }
    result
}
