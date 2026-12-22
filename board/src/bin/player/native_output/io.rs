//! Open-drain CS43131 bus over the stock GPIO pins, with TX service between bits.

use opendac_board::registers::{
    CRU_BASE, GRF_GPIO1A_IOMUX, GRF_GPIO2A_IOMUX, GRF_GPIO2B_IOMUX, SYSTICK_CTRL, SYSTICK_LOAD,
    SYSTICK_VAL,
};
use opendac_board::{
    codec::{ADDRESS, shutdown::Io},
    registers::{GPIO_EXT_PORT_OFFSET, GPIO1_BASE, GPIO2_BASE},
};

pub(super) const GPIO1A: u32 = GRF_GPIO1A_IOMUX;
const GPIO2A: u32 = GRF_GPIO2A_IOMUX;
const GPIO2B: u32 = GRF_GPIO2B_IOMUX;
const DIR1: u32 = GPIO1_BASE + 4;
const DIR2: u32 = GPIO2_BASE + 4;
const PAD1: u32 = GPIO1_BASE + GPIO_EXT_PORT_OFFSET;
const PAD2: u32 = GPIO2_BASE + GPIO_EXT_PORT_OFFSET;
const RAIL: u32 = 1 << 4;
const WAKE: u32 = 1 << 2;
const SCL: u32 = 1 << 13;
const SDA: u32 = 1 << 12;
const LINES: u32 = SCL | SDA;
const TICKS: u32 = SYSTICK_VAL;
const TICKS_MASK: u32 = 0x00ff_ffff;

const BUS_IDLE: u8 = 60;
const NACK: u8 = 61;
const BUS_LINE: u8 = 62;
const TIMER: u8 = 63;
pub(super) const GPIO: u8 = 64;

pub(super) fn read(address: u32) -> u32 {
    // SAFETY: module callers use aligned, accessible GPIO, GRF, CRU, I2S and SysTick registers.
    #[expect(unsafe_code)]
    unsafe {
        (address as *const u32).read_volatile()
    }
}

pub(super) fn write(address: u32, value: u32) {
    // SAFETY: exclusive foreground access to the documented writable fields.
    #[expect(unsafe_code)]
    unsafe {
        (address as *mut u32).write_volatile(value)
    }
}

fn drive(address: u32, mask: u32, value: u32) {
    write(address, (read(address) & !mask) | value);
}

pub(super) fn preflight() -> Result<(), u8> {
    // Both supported APLL profiles leave the system core at 48 MHz. The
    // pipeline holds that profile throughout this session.
    let cpu = read(CRU_BASE + 0x14) as u16;
    let pll = read(CRU_BASE + 0x4) as u16;
    if read(CRU_BASE) as u16 != 0x4020
        || read(CRU_BASE + 0x8) != 1
        || read(CRU_BASE + 0x10) as u16 & 0x3f01 != 1
        || !matches!((cpu, pll), (0x0330, 0x9501) | (0x0333, 0x9441))
        || read(SYSTICK_CTRL) & 7 != 5
        || read(SYSTICK_LOAD) != TICKS_MASK
        || read(TICKS) == read(TICKS)
    {
        return Err(TIMER);
    }
    if read(CRU_BASE + 0xa4) & (1 << 5) != 0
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

pub(super) fn exception_bus_idle() -> bool {
    check_bus().is_ok()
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
        let spent = elapsed(start);
        if spent >= ticks {
            return Ok(());
        }
        #[cfg(virtual_nano_irq)]
        opendac_board::decode_core::virtual_wait((ticks - spent) / 48);
    }
    Err(TIMER)
}

pub(super) struct Bus<'a, P = Pins> {
    pub service: &'a mut dyn FnMut() -> Result<(), u8>,
    transfer: u8,
    interrupted: Result<(), u8>,
    pins: P,
}

pub(super) trait BusPins {
    fn check(&self) -> Result<(), u8>;
    fn drive(&mut self, low: u32);
    fn sample(&self) -> u32;
    fn delay(&mut self) -> Result<(), u8>;
}

pub(super) struct Pins;

impl BusPins for Pins {
    fn check(&self) -> Result<(), u8> {
        check_bus()
    }

    fn drive(&mut self, low: u32) {
        lines(low);
    }

    fn sample(&self) -> u32 {
        read(PAD2)
    }

    fn delay(&mut self) -> Result<(), u8> {
        wait_ticks(5 * 48)
    }
}

// Internal sentinel so an accumulated deadline remains distinguishable from
// a stalled timer in a single edge wait. Both map to the public TIMER fault.
const DEADLINE: u8 = 73;
pub(super) const UNMUTE_US: u32 = 30_000;
pub(super) const UPDATE_US: u32 = 15_000;
pub(super) const EMERGENCY_MUTE_US: u32 = 15_000;

pub(super) fn bounded<T>(
    limit_us: u32,
    service: &mut dyn FnMut() -> Result<(), u8>,
    operation: impl FnOnce(&mut Bus<'_>) -> Result<T, u8>,
) -> (Result<T, u8>, u32) {
    bounded_with_clock(limit_us, service, || read(TICKS), Pins, operation)
}

fn bounded_with_clock<T, P>(
    limit_us: u32,
    service: &mut dyn FnMut() -> Result<(), u8>,
    ticks: impl Fn() -> u32,
    pins: P,
    operation: impl FnOnce(&mut Bus<'_, P>) -> Result<T, u8>,
) -> (Result<T, u8>, u32) {
    let start = ticks();
    let elapsed = || start.wrapping_sub(ticks()) & TICKS_MASK;
    let mut serviced = || {
        if elapsed() >= limit_us * 48 {
            return Err(DEADLINE);
        }
        service()?;
        if elapsed() >= limit_us * 48 {
            return Err(DEADLINE);
        }
        Ok(())
    };
    let mut bus = Bus {
        service: &mut serviced,
        transfer: 0,
        interrupted: Ok(()),
        pins,
    };
    let result = operation(&mut bus);
    let ticks = elapsed();
    let result = result.and_then(|value| {
        if ticks >= limit_us * 48 {
            Err(DEADLINE)
        } else {
            Ok(value)
        }
    });
    let time = (ticks / 48).min(u16::MAX.into());
    match result {
        Ok(value) => (Ok(value), (1 << 30) | time),
        Err(fault) => {
            let deadline = fault == DEADLINE;
            let fault = if deadline { TIMER } else { fault };
            let detail = (1 << 30)
                | (u32::from(deadline) << 29)
                | (u32::from(bus.transfer) << 24)
                | (u32::from(fault) << 16)
                | time;
            (Err(fault), detail)
        }
    }
}

impl<'a> Bus<'a> {
    pub(super) fn new(service: &'a mut dyn FnMut() -> Result<(), u8>) -> Self {
        Self {
            service,
            transfer: 0,
            interrupted: Ok(()),
            pins: Pins,
        }
    }
}

impl<P: BusPins> Bus<'_, P> {
    #[inline(never)]
    fn service_edge(&mut self) {
        if self.interrupted.is_ok() {
            self.interrupted = (self.service)();
        }
    }

    fn edge(&mut self, low: u32) -> Result<(), u8> {
        self.pins.drive(SCL | low);
        self.service_edge();
        self.pins.delay()?;
        self.pins.drive(low);
        for _ in 0..128 {
            if self.pins.sample() & SCL != 0 {
                return self.pins.delay();
            }
            self.service_edge();
            self.interrupted?;
            self.pins.delay()?;
        }
        Err(BUS_LINE)
    }

    fn byte(&mut self, byte: u8) -> Result<(), u8> {
        for bit in (0..8).rev() {
            let low = if byte & (1 << bit) == 0 { SDA } else { 0 };
            self.edge(low)?;
            if low == 0 && self.pins.sample() & SDA == 0 {
                return Err(BUS_LINE);
            }
            self.pins.drive(SCL | low);
        }
        self.edge(0)?;
        let ack = self.pins.sample() & SDA == 0;
        self.pins.drive(SCL);
        if ack { Ok(()) } else { Err(NACK) }
    }

    #[inline(never)]
    fn start(&mut self, address: u8) -> Result<(), u8> {
        if address != ADDRESS {
            return Err(BUS_IDLE);
        }
        self.transfer = (self.transfer + 1).min(15);
        self.interrupted = Ok(());
        (self.service)()?;
        self.pins.check()?;
        self.pins.delay()?;
        self.pins.drive(SDA);
        Ok(())
    }

    #[inline(never)]
    fn stop(&mut self) -> Result<(), u8> {
        // Even after service fails, edge still clocks unstretched bits.
        // Lower SCL before taking SDA low, then release SDA with SCL high.
        self.pins.drive(SCL);
        let stop = self.edge(SDA);
        self.pins.drive(0);
        stop?;
        self.pins.delay()?;
        self.pins.check()
    }

    fn transaction<T>(
        &mut self,
        address: u8,
        transfer: impl FnOnce(&mut Self) -> Result<T, u8>,
    ) -> Result<T, u8> {
        self.start(address)?;
        let result = (|| {
            self.pins.delay()?;
            self.pins.drive(LINES);
            transfer(self)
        })();
        let stop = self.stop();
        self.interrupted?;
        if matches!(result, Ok(_) | Err(NACK)) {
            stop?;
        }
        result
    }
}

impl<P: BusPins> Io for Bus<'_, P> {
    type Error = u8;

    fn verify_output_isolated(&mut self) -> Result<(), u8> {
        // Used only by the muted format setup after verified FE/AB on this
        // board. The external-enable candidate stays actively driven low.
        awake(false)
    }

    fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), u8> {
        self.transaction(address, |io| {
            io.byte(address << 1)?;
            io.interrupted?;
            for &byte in bytes {
                io.byte(byte)?;
                io.interrupted?;
            }
            Ok(())
        })
    }

    fn read_one(&mut self, address: u8) -> Result<u8, u8> {
        self.transaction(address, |io| {
            io.byte((address << 1) | 1)?;
            // Once a read address is ACKed, the codec can own SDA. Clock
            // out the byte and NACK it even if service has already failed.
            let mut byte = 0;
            for _ in 0..8 {
                io.edge(0)?;
                byte = (byte << 1) | u8::from(io.pins.sample() & SDA != 0);
                io.pins.drive(SCL);
            }
            io.edge(0)?;
            if io.pins.sample() & SDA == 0 {
                return Err(BUS_LINE);
            }
            io.pins.drive(SCL);
            Ok(byte)
        })
    }

    fn wait_us(&mut self, minimum_us: u32) -> Result<(), u8> {
        let start = read(TICKS);
        let ticks = minimum_us * 48;
        // All call sites wait for less than one SysTick wrap (349 ms).
        // Keep service gaps to a few us even through the 150 ms mute guard.
        for _ in 0..minimum_us {
            (self.service)()?;
            if elapsed(start) >= ticks {
                return Ok(());
            }
            #[cfg(virtual_nano_irq)]
            opendac_board::decode_core::virtual_wait(
                (ticks.saturating_sub(elapsed(start)) / 48).min(500),
            );
            #[cfg(not(virtual_nano_irq))]
            wait_ticks(5 * 48)?;
        }
        Err(TIMER)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    #[test]
    fn delayed_unmute_can_exceed_the_steady_budget_but_is_still_bounded() {
        for (limit, delay, result, detail) in [
            (UNMUTE_US, 16_000, Ok(()), 0x4000_3e80),
            (UPDATE_US, 16_000, Err(TIMER), 0x663f_3e80),
            (UNMUTE_US, 30_000, Err(TIMER), 0x663f_7530),
            (EMERGENCY_MUTE_US, 16_000, Err(TIMER), 0x663f_3e80),
        ] {
            let ticks = Cell::new(1);
            let mut calls = 0;
            let actual = bounded_with_clock(
                limit,
                &mut || {
                    calls += 1;
                    ticks.set(1u32.wrapping_sub(delay * 48) & TICKS_MASK);
                    Ok(())
                },
                || ticks.get(),
                Pins,
                |bus| {
                    bus.transfer = 6;
                    (bus.service)()
                },
            );
            assert_eq!(calls, 1);
            assert_eq!(actual, (result, detail));
        }
    }

    #[test]
    fn edge_timeout_and_post_transfer_deadline_have_distinct_details() {
        let ticks = Cell::new(0);
        let run = |fault| {
            ticks.set(0);
            bounded_with_clock(
                UNMUTE_US,
                &mut || Ok(()),
                || ticks.get(),
                Pins,
                |bus| {
                    bus.transfer = 5;
                    (bus.service)()?;
                    ticks.set(0u32.wrapping_sub(31_000 * 48) & TICKS_MASK);
                    fault
                },
            )
        };
        assert_eq!(run(Err(TIMER)), (Err(TIMER), 0x453f_7918));
        assert_eq!(run(Ok(())), (Err(TIMER), 0x653f_7918));
    }

    #[derive(Default)]
    struct Readback {
        driven_low: u32,
        clock: u8,
        reading: bool,
        read_value: u8,
        active: bool,
        stops: Vec<u8>,
    }

    impl BusPins for &mut Readback {
        fn check(&self) -> Result<(), u8> {
            if self.active || self.sample() != LINES {
                return Err(BUS_IDLE);
            }
            Ok(())
        }

        fn drive(&mut self, low: u32) {
            match (self.driven_low, low) {
                (0, SDA) => {
                    assert!(!self.active);
                    self.active = true;
                    self.clock = 0;
                    self.reading = false;
                }
                (before, after) if before & SCL != 0 && after & SCL == 0 => {
                    self.clock += 1;
                    if self.clock == 8 {
                        self.reading = after & SDA == 0;
                    }
                    if self.reading && self.clock == 18 {
                        assert_eq!(after & SDA, 0, "master must NACK the read byte");
                    }
                }
                (SDA, 0) if self.sample() & SCL != 0 && !self.holds_sda() => {
                    self.stops.push(self.clock);
                    self.active = false;
                }
                _ => {}
            }
            self.driven_low = low;
        }

        fn sample(&self) -> u32 {
            let slave = if self.holds_sda() { SDA } else { 0 };
            LINES & !(self.driven_low | slave)
        }

        fn delay(&mut self) -> Result<(), u8> {
            Ok(())
        }
    }

    impl Readback {
        fn holds_sda(&self) -> bool {
            self.active
                && if self.reading {
                    self.clock == 9
                        || (10..=17).contains(&self.clock)
                            && self.read_value & (1 << (17 - self.clock)) == 0
                } else {
                    self.clock != 0 && self.clock.is_multiple_of(9)
                }
        }
    }

    #[test]
    fn deadline_during_readback_clocks_the_nack_and_stop_before_mute_can_retry() {
        // Expire on every edge from address through STOP. The first two
        // transfers model the gain write and readback register pointer.
        for bit in 1..=19 {
            let mut pins = Readback::default();
            let ticks = Cell::new(0);
            let mut calls = 0;
            let expire_at = (2 + 6 * 9) + (2 + 5 * 9) + 1 + bit;
            let actual = bounded_with_clock(
                UPDATE_US,
                &mut || {
                    calls += 1;
                    if calls == expire_at {
                        ticks.set(0u32.wrapping_sub(UPDATE_US * 48));
                    }
                    Ok(())
                },
                || ticks.get(),
                &mut pins,
                |bus| {
                    bus.write(ADDRESS, &[9, 0, 2, 1, 40])?;
                    bus.write(ADDRESS, &[9, 0, 2, 1])?;
                    bus.read_one(ADDRESS)
                },
            );
            assert_eq!(calls, expire_at);
            assert_eq!(actual, (Err(TIMER), 0x633f_3a98));
            assert_eq!(pins.stops, [55, 46, 19]);
            pins.read_value = 0xcf;
            assert_eq!(
                bounded_with_clock(
                    EMERGENCY_MUTE_US,
                    &mut || Ok(()),
                    || 0,
                    &mut pins,
                    |bus| super::super::set(bus, 0x090003, 0xcf),
                )
                .0,
                Ok(())
            );
            assert_eq!(pins.stops, [55, 46, 19, 55, 46, 19]);
        }
    }

    #[test]
    fn deadline_during_write_stops_after_the_current_byte() {
        let mut pins = Readback::default();
        let ticks = Cell::new(0);
        let mut calls = 0;
        let result = bounded_with_clock(
            UPDATE_US,
            &mut || {
                calls += 1;
                if calls == 12 {
                    ticks.set(0u32.wrapping_sub(UPDATE_US * 48));
                }
                Ok(())
            },
            || ticks.get(),
            &mut pins,
            |bus| bus.write(ADDRESS, &[9, 0, 2, 1, 40]),
        );
        assert_eq!(calls, 12);
        assert_eq!(result, (Err(TIMER), 0x613f_3a98));
        assert_eq!(pins.stops, [19]);
    }
}
