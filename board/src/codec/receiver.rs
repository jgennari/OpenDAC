//! Offline receiver setup between verified muted rails and isolated HP startup.
//! Uses the Live receiver's framing and clock-ready guard. No GPIO mapping.
use super::{ADDRESS, FORMAT, POWER, selector, shutdown::Io, write_packet};

/// Raw filter, gain and balance settings. The isolated diagnostic accepts a
/// filter selection but overrides analog gain and balance with one safe preset.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub filter: u8,
    pub gain: u8,
    pub balance: u8,
}

impl Settings {
    pub fn filter_code(self) -> Option<u8> {
        [0x02, 0x42, 0x82, 0xc2, 0x22]
            .get(self.filter as usize)
            .copied()
    }

    /// Requested HP control and B/A attenuation at nominal digital level.
    /// For comparison only. Never applied by the muted diagnostic.
    pub fn requested_levels(self) -> (u8, u8, u8) {
        (
            if self.gain == 0 { 0x10 } else { 0x31 },
            self.balance.saturating_sub(12),
            12u8.saturating_sub(self.balance),
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    Io(E),
    Mismatch(u32, u8),
    ClockFault(u8),
    Timeout,
}

fn read<I: Io>(io: &mut I, reg: u32) -> Result<u8, Error<I::Error>> {
    io.write(ADDRESS, &selector(reg)).map_err(Error::Io)?;
    io.read_one(ADDRESS).map_err(Error::Io)
}

fn check<I: Io>(io: &mut I, reg: u32, expected: u8) -> Result<(), Error<I::Error>> {
    let actual = read(io, reg)?;
    if actual != expected {
        return Err(Error::Mismatch(reg, actual));
    }
    Ok(())
}

fn set<I: Io>(io: &mut I, reg: u32, value: u8) -> Result<(), Error<I::Error>> {
    io.write(ADDRESS, &write_packet(reg, value))
        .map_err(Error::Io)?;
    if reg == 0x010006 {
        // DS1155F2 Table 3-21, note 6. Wait after STOP before selecting for readback.
        io.wait_us(150).map_err(Error::Io)?;
    }
    check(io, reg, value)
}

/// Select the direct XTAL system clock while HP and ASP are powered down.
/// The caller maintains isolation and owns clocks, reset and the register bank.
pub fn prepare_crystal<I: Io>(io: &mut I) -> Result<(), Error<I::Error>> {
    io.verify_output_isolated().map_err(Error::Io)?;
    check(io, POWER, 0xfe)?;
    check(io, 0x090003, 0xab)?;
    read(io, 0x0f0000)?;
    set(io, 0x0f0010, 0xe7)?;
    set(io, 0x020052, 2)?;
    set(io, POWER, 0xf6)?;
    for _ in 0..128 {
        let irq = read(io, 0x0f0000)?;
        if irq & 0x0a != 0 {
            return Err(Error::ClockFault(irq));
        }
        if irq & 0x10 != 0 {
            return set(io, 0x010006, 4);
        }
    }
    Err(Error::Timeout)
}

/// Caller maintains isolation and owns clocks, reset and the register bank.
/// On failure keep isolation engaged and require independent recovery.
pub fn prepare<I: Io>(io: &mut I, settings: Settings) -> Result<(), Error<I::Error>> {
    prepare_crystal(io)?;
    for &(reg, value) in FORMAT {
        set(io, reg, value)?;
    }
    set(io, 0x01000b, 2)?;
    set(io, 0x01000d, 2)?;
    if let Some(filter) = settings.filter_code() {
        set(io, 0x090000, filter)?;
    }
    set(io, 0x080000, 0x10)?;
    set(io, 0x0f0010, 0x87)?;
    set(io, 0x0f0011, 0)?;
    read(io, 0x0f0001)?;
    check(io, 0x090003, 0xab)?;
    check(io, POWER, 0xf6)?;
    set(io, POWER, 0xb6)
}
