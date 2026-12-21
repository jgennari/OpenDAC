//! Open-drain CS43131 bus over the stock GPIO pins, with TX service between bits.
use echolab_board::{
    codec::{ADDRESS, shutdown::Io},
    registers::{GPIO_EXT_PORT_OFFSET, GPIO1_BASE, GPIO2_BASE},
};

pub(super) const GPIO1A: u32 = 0x5001_0020;
const GPIO2A: u32 = 0x5001_0040;
const GPIO2B: u32 = 0x5001_0044;
const DIR1: u32 = GPIO1_BASE + 4;
const DIR2: u32 = GPIO2_BASE + 4;
const PAD1: u32 = GPIO1_BASE + GPIO_EXT_PORT_OFFSET;
const PAD2: u32 = GPIO2_BASE + GPIO_EXT_PORT_OFFSET;
const RAIL: u32 = 1 << 4;
const WAKE: u32 = 1 << 2;
const SCL: u32 = 1 << 13;
const SDA: u32 = 1 << 12;
const LINES: u32 = SCL | SDA;
const TICKS: u32 = 0xe000_e018;
const TICKS_MASK: u32 = 0x00ff_ffff;

const BUS_IDLE: u8 = 60;
const NACK: u8 = 61;
const BUS_LINE: u8 = 62;
const TIMER: u8 = 63;
pub(super) const GPIO: u8 = 64;

pub(super) fn read(address: u32) -> u32 {
    // SAFETY: module callers use aligned, accessible GPIO, GRF, CRU, I2S and SysTick registers.
    unsafe { (address as *const u32).read_volatile() }
}

pub(super) fn write(address: u32, value: u32) {
    // SAFETY: exclusive foreground access to the documented writable fields.
    unsafe { (address as *mut u32).write_volatile(value) }
}

fn drive(address: u32, mask: u32, value: u32) {
    write(address, (read(address) & !mask) | value);
}

pub(super) fn preflight() -> Result<(), u8> {
    // Both supported APLL profiles leave the system core at 48 MHz. The
    // pipeline holds that profile throughout this session.
    let cpu = read(0x4018_0014) as u16;
    let pll = read(0x4018_0004) as u16;
    if read(0x4018_0000) as u16 != 0x4020
        || read(0x4018_0008) != 1
        || read(0x4018_0010) as u16 & 0x3f01 != 1
        || !matches!((cpu, pll), (0x0330, 0x9501) | (0x0333, 0x9441))
        || read(0xe000_e010) & 7 != 5
        || read(0xe000_e014) != TICKS_MASK
        || read(TICKS) == read(TICKS)
    {
        return Err(TIMER);
    }
    if read(0x4018_00a4) & (1 << 5) != 0
        || read(GPIO1A) & 0x0300 != 0
        || read(GPIO2A) & 0x0030 != 0
        || (read(GPIO1_BASE) | read(DIR1) | read(PAD1)) & RAIL != 0
        || (read(GPIO2_BASE) | read(DIR2) | read(PAD2)) & WAKE != 0
    {
        return Err(GPIO);
    }
    check_bus()
}

pub(super) fn claim() -> Result<(), u8> {
    drive(DIR1, RAIL, RAIL);
    drive(DIR2, WAKE, WAKE);
    if read(DIR1) & RAIL == 0 || read(DIR2) & WAKE == 0 || !rails_low() || read(PAD2) & WAKE != 0 {
        return Err(GPIO);
    }
    wait_ticks(2_200 * 48)?;
    drive(GPIO2_BASE, WAKE, WAKE);
    wait_ticks(22_000 * 48)?;
    awake(false)
}

pub(super) fn awake(rail: bool) -> Result<(), u8> {
    if read(DIR1) & RAIL == 0
        || read(DIR2) & WAKE == 0
        || read(PAD2) & WAKE == 0
        || (read(PAD1) & RAIL != 0) != rail
    {
        return Err(GPIO);
    }
    Ok(())
}

pub(super) fn rail(on: bool) {
    drive(GPIO1_BASE, RAIL, if on { RAIL } else { 0 });
}

fn rails_low() -> bool {
    (read(GPIO1_BASE) | read(PAD1)) & RAIL == 0
}

pub(super) fn release() -> Result<(), u8> {
    if !rails_low() {
        return Err(GPIO);
    }
    drive(GPIO2_BASE, WAKE, 0);
    wait_ticks(2_200 * 48)?;
    drive(DIR2, WAKE, 0);
    drive(DIR1, RAIL, 0);
    if (read(GPIO2_BASE) | read(PAD2) | read(DIR2)) & WAKE != 0
        || read(DIR1) & RAIL != 0
        || !rails_low()
    {
        return Err(GPIO);
    }
    Ok(())
}

fn check_bus() -> Result<(), u8> {
    if read(GPIO2B) & 0x0f00 != 0
        || (read(DIR2) | read(GPIO2_BASE)) & LINES != 0
        || read(PAD2) & LINES != LINES
    {
        return Err(BUS_IDLE);
    }
    Ok(())
}

fn lines(low: u32) {
    drive(DIR2, LINES, low);
}

fn elapsed(start: u32) -> u32 {
    start.wrapping_sub(read(TICKS)) & TICKS_MASK
}

fn wait_ticks(ticks: u32) -> Result<(), u8> {
    let start = read(TICKS);
    // A stalled timer cannot hang with the codec or DMA exclusively owned.
    for _ in 0..ticks {
        if elapsed(start) >= ticks {
            return Ok(());
        }
    }
    Err(TIMER)
}

pub(super) struct Bus<'a>(pub &'a mut dyn FnMut() -> Result<(), u8>);

/// Bound all transfers in one live update, including SCL stretch polling.
/// Allow 15 ms for the six transfers of a verified unmute, including TX
/// service between bus edges. The 4 ms wire-oriented budget expired in the
/// linked 96 kHz replay while the callback was still servicing silent TX.
pub(super) fn bounded<T>(
    service: &mut dyn FnMut() -> Result<(), u8>,
    operation: impl FnOnce(&mut Bus<'_>) -> Result<T, u8>,
) -> Result<T, u8> {
    let start = read(TICKS);
    let within_budget = || {
        if elapsed(start) < 15_000 * 48 {
            Ok(())
        } else {
            Err(TIMER)
        }
    };
    let result = operation(&mut Bus(&mut || {
        service()?;
        within_budget()
    }))?;
    within_budget()?;
    Ok(result)
}

impl Bus<'_> {
    fn edge(&mut self, low: u32) -> Result<(), u8> {
        lines(SCL | low);
        (self.0)()?;
        wait_ticks(5 * 48)?;
        lines(low);
        for _ in 0..128 {
            if read(PAD2) & SCL != 0 {
                return wait_ticks(5 * 48);
            }
            (self.0)()?;
            wait_ticks(5 * 48)?;
        }
        Err(BUS_LINE)
    }

    fn byte(&mut self, byte: u8) -> Result<(), u8> {
        for bit in (0..8).rev() {
            let low = if byte & (1 << bit) == 0 { SDA } else { 0 };
            self.edge(low)?;
            if low == 0 && read(PAD2) & SDA == 0 {
                return Err(BUS_LINE);
            }
            lines(SCL | low);
        }
        self.edge(0)?;
        let ack = read(PAD2) & SDA == 0;
        lines(SCL);
        if ack { Ok(()) } else { Err(NACK) }
    }

    fn transaction<T>(
        &mut self,
        transfer: impl FnOnce(&mut Self) -> Result<T, u8>,
    ) -> Result<T, u8> {
        (self.0)()?;
        check_bus()?;
        wait_ticks(5 * 48)?;
        lines(SDA);
        let result = (|| {
            wait_ticks(5 * 48)?;
            lines(LINES);
            let result = transfer(self);
            if matches!(result, Ok(_) | Err(NACK)) {
                self.edge(SDA)?;
                lines(0);
                wait_ticks(5 * 48)?;
                check_bus()?;
            }
            result
        })();
        if result.is_err() {
            lines(0);
        }
        result
    }
}

impl Io for Bus<'_> {
    type Error = u8;

    fn verify_output_isolated(&mut self) -> Result<(), u8> {
        // Used only by the muted format setup after verified FE/AB on this
        // board. The external-enable candidate stays actively driven low.
        awake(false)
    }

    fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), u8> {
        if address != ADDRESS {
            return Err(BUS_IDLE);
        }
        self.transaction(|io| {
            io.byte(address << 1)?;
            for &byte in bytes {
                io.byte(byte)?;
            }
            Ok(())
        })
    }

    fn read_one(&mut self, address: u8) -> Result<u8, u8> {
        if address != ADDRESS {
            return Err(BUS_IDLE);
        }
        self.transaction(|io| {
            io.byte((address << 1) | 1)?;
            let mut byte = 0;
            for _ in 0..8 {
                io.edge(0)?;
                byte = (byte << 1) | u8::from(read(PAD2) & SDA != 0);
                lines(SCL);
            }
            io.edge(0)?;
            if read(PAD2) & SDA == 0 {
                return Err(BUS_LINE);
            }
            lines(SCL);
            Ok(byte)
        })
    }

    fn wait_us(&mut self, minimum_us: u32) -> Result<(), u8> {
        let start = read(TICKS);
        let ticks = minimum_us * 48;
        // All call sites wait for less than one SysTick wrap (349 ms).
        // Keep service gaps to a few us even through the 150 ms mute guard.
        for _ in 0..minimum_us {
            (self.0)()?;
            if elapsed(start) >= ticks {
                return Ok(());
            }
            wait_ticks(5 * 48)?;
        }
        Err(TIMER)
    }
}
