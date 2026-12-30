//! Polled RKNanoD SDMMC0 host for the Echo Nano removable slot.

use super::{Command, Data, Error, Host, Limits, Phase, Response};
use crate::registers::GPIO0_BASE;
use core::task::Poll;

const SD: u32 = 0x6002_0000;
const CRU: u32 = 0x4018_0000;
const GRF: u32 = 0x5001_0000;
const CLOCK_SELECT: u32 = CRU + 0x30;
const CARD_GATE: u32 = CRU + 0x84;
const BUS_GATE: u32 = CRU + 0x98;
const GPIO_GATE: u32 = CRU + 0xa4;
const RESET: u32 = CRU + 0xc4;
const GPIO_DIR: u32 = GPIO0_BASE + 0x04;
const GPIO_INTEN: u32 = GPIO0_BASE + 0x30;
const GPIO_INTMASK: u32 = GPIO0_BASE + 0x34;
const GPIO_EDGE: u32 = GPIO0_BASE + 0x38;
const GPIO_POLARITY: u32 = GPIO0_BASE + 0x3c;
const GPIO_RAW: u32 = GPIO0_BASE + 0x44;
const GPIO_DEBOUNCE: u32 = GPIO0_BASE + 0x48;
const GPIO_EOI: u32 = GPIO0_BASE + 0x4c;
const GPIO_LEVEL: u32 = GPIO0_BASE + 0x50;
const DETECT: u32 = 1 << 11;

const CTRL: u32 = SD;
const PWREN: u32 = SD + 0x04;
const CLKDIV: u32 = SD + 0x08;
const CLKENA: u32 = SD + 0x10;
const TMOUT: u32 = SD + 0x14;
const CTYPE: u32 = SD + 0x18;
const BLKSIZ: u32 = SD + 0x1c;
const BYTCNT: u32 = SD + 0x20;
const INTMASK: u32 = SD + 0x24;
const CMDARG: u32 = SD + 0x28;
const CMD: u32 = SD + 0x2c;
const RESP0: u32 = SD + 0x30;
const RINTSTS: u32 = SD + 0x44;
const STATUS: u32 = SD + 0x48;
const FIFOTH: u32 = SD + 0x4c;
const FIFO: u32 = SD + 0x200;

const START: u32 = 1 << 31;
const UPDATE_CLOCK: u32 = 0x8020_2000;
const RESET_ALL: u32 = 7;
#[cfg(any(feature = "audio-engine-output-irq", test))]
const RETIRE_POLLS: u32 = 1024;
const RAW_CLEAR: u32 = 0xffff;
const COMMAND_DONE: u32 = 1 << 2;
const TRANSFER_OVER: u32 = 1 << 3;
const RX_REQUEST: u32 = 1 << 5;
const TX_REQUEST: u32 = 1 << 4;
const FAULTS: u32 = 0xbfc2;
const FIFO_EMPTY: u32 = 1 << 2;
const FIFO_FULL: u32 = 1 << 3;
const DATA_BUSY: u32 = 1 << 9;
const DATA_FSM_BUSY: u32 = 1 << 10;
const CLOCK_UPDATE_US: u32 = 5_000;
const COMMAND_US: u32 = 20_000;
const DATA_US: u32 = 100_000;
// Allow for card programming between blocks and after the stop response.
const PAIR_WRITE_US: u32 = 500_000;
const STOP_BUSY_US: u32 = 500_000;
#[cfg(feature = "player")]
const NATIVE_DATA_SLICE_US: u32 = 90;
#[cfg(feature = "player")]
const NATIVE_DATA_SLICE_POLLS: usize = 512;
const IDLE_US: u32 = 100_000;
const RETRY_US: u32 = 10_000;
const POWER_UP_US: u32 = 1_100_000;
const SETUP_POLLS: u32 = 1_000_000;

// CLKSEL7[7] selects the 24 MHz crystal and [4:0] divides by the field plus one.
// The upper halfword masks writes to just those fields.
const OSC_CLOCK_SELECT: u32 = if cfg!(feature = "player") {
    0x009f_0080 // 24 MHz / 1
} else {
    0x009f_0082 // 24 MHz / 3
};
// CLKDIV divides by twice its value, giving 400 kHz with either source rate.
const IDENTIFY_DIVIDER: u32 = if cfg!(feature = "player") { 30 } else { 10 };

/// Pair with the controller's elapsed-time checks. Poll counts provide a
/// second bound if the adapter's timer stops advancing.
pub const NATIVE_LIMITS: Limits = Limits {
    polls: 1_000_000,
    attempts: 112,
};

/// Platform adapter for aligned, ordered 32-bit accesses. The player must own
/// SDMMC0 and GPIO0.11 exclusively and serialize GPIO0 register RMW with any
/// other GPIO0 users. Controller 1 and interrupt delivery are left alone.
pub trait Registers {
    fn read32(&mut self, address: u32) -> u32;
    fn write32(&mut self, address: u32, value: u32);

    /// Wrapping, free-running microseconds. Must advance during synchronous
    /// waits and remain monotonic across CPU clock changes and interrupt work.
    fn now_us(&mut self) -> u32;
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Request {
    Idle,
    Response(Command),
    Read { words: u16, total: u16 },
    Write { words: u16, total: u16 },
    StopPending,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum IdleWait {
    None,
    Busy,
    StopBusy,
    Retry,
}

/// Exclusive SDMMC0 session. Call prepare before initializing a Card and
/// power_off when leaving Music or before handing off the machine.
pub struct Controller<R> {
    regs: R,
    powered: bool,
    present: bool,
    request: Request,
    phase_at: u32,
    idle_wait: IdleWait,
    power_up_at: Option<u32>,
    #[cfg(any(feature = "audio-engine-output-irq", test))]
    checked_retirement: bool,
    #[cfg(any(feature = "audio-engine-output-irq", test))]
    retirement_failed: bool,
    #[cfg(feature = "audio-engine-output-irq")]
    fast_stream: bool,
    #[cfg(feature = "audio-engine-output-irq")]
    defer_abort_reset: bool,
}

impl<R: Registers> Controller<R> {
    pub const fn new(regs: R) -> Self {
        Self {
            regs,
            powered: false,
            present: false,
            request: Request::Idle,
            phase_at: 0,
            idle_wait: IdleWait::None,
            power_up_at: None,
            #[cfg(any(feature = "audio-engine-output-irq", test))]
            checked_retirement: false,
            #[cfg(any(feature = "audio-engine-output-irq", test))]
            retirement_failed: false,
            #[cfg(feature = "audio-engine-output-irq")]
            fast_stream: false,
            #[cfg(feature = "audio-engine-output-irq")]
            defer_abort_reset: false,
        }
    }

    /// Inspect retained platform counters without touching the controller.
    pub fn registers(&self) -> &R {
        &self.regs
    }

    /// Configure detect and power, then establish a 400 kHz one-bit clock.
    /// A missing card returns before accessing the SDMMC register bank.
    pub fn prepare(&mut self) -> Result<(), Error> {
        self.power_off();
        self.configure_detect();
        self.prepare_detected()
    }

    /// Remount the same insertion. Keep the removal edge latched throughout.
    #[cfg(any(feature = "audio-engine-output-irq", test))]
    pub fn prepare_same_card(&mut self) -> Result<(), Error> {
        self.present = true;
        self.prepare_detected()
    }

    fn prepare_detected(&mut self) -> Result<(), Error> {
        if !self.present() {
            return Err(Error::Removed);
        }

        #[cfg(feature = "audio-engine-output-irq")]
        {
            self.fast_stream = false;
        }
        self.regs.write32(BUS_GATE, 1 << 27);
        self.regs.write32(CARD_GATE, 1 << 24);
        self.regs.write32(CLOCK_SELECT, OSC_CLOCK_SELECT);
        self.powered = true;

        let result = self.prepare_powered();
        if result.is_err() {
            self.abort();
        }
        result
    }

    fn configure_detect(&mut self) {
        self.regs.write32(GPIO_GATE, 1 << 20);
        self.regs.write32(GRF + 0x04, 0x00c0_0000);
        self.gpio_bit(GPIO_DIR, false);
        self.gpio_bit(GPIO_INTMASK, true);
        self.gpio_bit(GPIO_INTEN, false);
        self.gpio_bit(GPIO_EDGE, true);
        self.gpio_bit(GPIO_POLARITY, true);
        self.gpio_bit(GPIO_DEBOUNCE, false);
        self.regs.write32(GPIO_EOI, DETECT);
        self.gpio_bit(GPIO_INTEN, true);
        self.present = true;
    }

    fn gpio_bit(&mut self, address: u32, set: bool) {
        let value = self.regs.read32(address) & !DETECT;
        self.regs
            .write32(address, value | if set { DETECT } else { 0 });
    }

    fn prepare_powered(&mut self) -> Result<(), Error> {
        // Stop inherited controller state before touching card power or mux.
        self.regs.write32(RESET, 0x0002_0002);
        self.delay(10)?;
        self.regs.write32(RESET, 0x0002_0000);
        self.regs.write32(INTMASK, 0);
        self.regs.write32(PWREN, 0);
        self.regs.write32(CTRL, RESET_ALL);
        self.wait_clear(CTRL, RESET_ALL)?;
        self.regs.write32(RINTSTS, RAW_CLEAR);
        self.regs.write32(CTYPE, 0);
        self.regs.write32(TMOUT, 0xffff_ff40);
        self.regs.write32(FIFOTH, 0x300f_0010);
        self.delay(20_000)?;

        self.regs.write32(GRF + 0x20, 0xfc00_5400);
        self.regs.write32(GRF + 0x24, 0x003f_0015);
        self.regs.write32(PWREN, 1);
        self.delay(20_000)?;
        self.set_clock(IDENTIFY_DIVIDER)
    }

    /// Invalidates the session, removes the controller power request and
    /// holds SDMMC0 in reset. It never issues a card command.
    pub fn power_off(&mut self) {
        self.present = false;
        self.request = Request::Idle;
        self.idle_wait = IdleWait::None;
        self.power_up_at = None;
        if self.powered {
            // PWREN may be inaccessible if preparation failed in reset.
            // Releasing reset before the explicit off write is safe: reset
            // has already cleared inherited transaction and power state.
            self.regs.write32(RESET, 0x0002_0000);
            self.regs.write32(INTMASK, 0);
            self.regs.write32(PWREN, 0);
            self.regs.write32(RESET, 0x0002_0002);
            self.regs.write32(CARD_GATE, 0x0100_0100);
            self.powered = false;
        }
    }

    /// Use checked retirement on card invalidation in the native session.
    #[cfg(any(feature = "audio-engine-output-irq", test))]
    pub fn require_checked_retirement(&mut self) {
        self.checked_retirement = true;
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub(super) fn defer_abort_reset(&mut self) {
        self.defer_abort_reset = true;
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub(super) fn start_fast_stream(&mut self) -> Result<(), Error> {
        self.check_ready()?;
        self.check_present()?;
        self.raw()?;
        if self.request != Request::Idle || !self.idle_status()? {
            return Err(Error::Invalidated);
        }
        // RKNanoD TRM §10.4.2: zero bypasses the divider. SDMMC0 already
        // uses the independent 24 MHz crystal, within SD default speed.
        self.set_clock(0)?;
        if self.regs.read32(CLKDIV) & 0xff != 0 {
            return Err(Error::Invalidated);
        }
        self.fast_stream = true;
        Ok(())
    }

    /// Whether cleanup after a failed preparation was verified. A card
    /// missing before preparation does not acquire the controller.
    #[cfg(any(feature = "audio-engine-output-irq", test))]
    pub fn retirement_failed(&self) -> bool {
        self.retirement_failed
    }

    /// Retire SDMMC0 without issuing a command or releasing an active reset.
    /// A failed readback is latched across subsequent retirement calls.
    #[cfg(any(feature = "audio-engine-output-irq", test))]
    pub fn power_off_checked(&mut self) -> Result<(), Error> {
        if self.retirement_failed {
            return Err(Error::Invalidated);
        }
        if self.powered {
            let retired = self.retire_hardware();
            self.retirement_failed = retired.is_err();
            retired?;
            self.powered = false;
        }
        self.present = false;
        self.request = Request::Idle;
        self.idle_wait = IdleWait::None;
        self.power_up_at = None;
        if self.regs.read32(RESET) & 2 == 0 || self.regs.read32(CARD_GATE) & 0x100 == 0 {
            self.retirement_failed = true;
            return Err(Error::Invalidated);
        }
        Ok(())
    }

    #[cfg(any(feature = "audio-engine-output-irq", test))]
    fn retire_hardware(&mut self) -> Result<(), Error> {
        // Only touch the SD bank with both clocks present and reset released.
        // An active CMD17 is canceled by reset. Never try to finish it on Stop.
        if self.regs.read32(RESET) & 2 == 0
            && self.regs.read32(BUS_GATE) & 0x800 == 0
            && self.regs.read32(CARD_GATE) & 0x100 == 0
            && self.request == Request::Idle
            && self.idle_status() == Ok(true)
        {
            self.regs.write32(INTMASK, 0);
            self.regs.write32(PWREN, 0);
        }
        self.regs.write32(RESET, 0x0002_0002);
        if self.regs.read32(RESET) & 2 == 0 {
            return Err(Error::Invalidated);
        }
        // Keep reset asserted while its signal crosses the peripheral clock
        // domains, even when the card was removed or the timer stopped.
        let start = self.regs.now_us();
        for _ in 0..RETIRE_POLLS {
            if self.regs.now_us().wrapping_sub(start) >= 10 {
                self.regs.write32(CARD_GATE, 0x0100_0100);
                return Ok(());
            }
        }
        Err(Error::Timeout(Phase::Idle))
    }

    fn delay(&mut self, us: u32) -> Result<(), Error> {
        let start = self.regs.now_us();
        for _ in 0..SETUP_POLLS {
            self.check_present()?;
            if self.regs.now_us().wrapping_sub(start) >= us {
                return Ok(());
            }
        }
        Err(Error::Timeout(Phase::Idle))
    }

    fn wait_clear(&mut self, address: u32, mask: u32) -> Result<(), Error> {
        let start = self.regs.now_us();
        for _ in 0..SETUP_POLLS {
            self.check_present()?;
            if self.regs.read32(address) & mask == 0 {
                return Ok(());
            }
            if self.regs.now_us().wrapping_sub(start) >= CLOCK_UPDATE_US {
                break;
            }
        }
        Err(Error::Timeout(Phase::Idle))
    }

    fn update_clock(&mut self) -> Result<(), Error> {
        self.check_present()?;
        self.regs.write32(CMD, UPDATE_CLOCK);
        self.wait_clear(CMD, START)?;
        self.raw()?;
        Ok(())
    }

    fn set_clock(&mut self, divider: u32) -> Result<(), Error> {
        self.regs.write32(CLKENA, 0);
        self.update_clock()?;
        self.regs.write32(CLKDIV, divider);
        self.update_clock()?;
        self.regs.write32(CLKENA, 1);
        self.update_clock()
    }

    fn check_present(&mut self) -> Result<(), Error> {
        if self.present() {
            Ok(())
        } else {
            Err(Error::Removed)
        }
    }

    fn raw(&mut self) -> Result<u32, Error> {
        let raw = self.regs.read32(RINTSTS);
        let faults = raw & FAULTS;
        if faults != 0 {
            return Err(Error::Controller(faults));
        }
        Ok(raw)
    }

    fn check_ready(&self) -> Result<(), Error> {
        if self.powered && self.present {
            Ok(())
        } else {
            Err(Error::Invalidated)
        }
    }

    fn idle_status(&mut self) -> Result<bool, Error> {
        let status = self.regs.read32(STATUS);
        if self.regs.read32(CMD) & START != 0 || status & (DATA_BUSY | DATA_FSM_BUSY) != 0 {
            return Ok(false);
        }
        if status & FIFO_EMPTY == 0 {
            return Err(Error::BadLength);
        }
        Ok(true)
    }

    #[cold]
    fn wait_bootstrap_idle(&mut self) -> Result<(), Error> {
        for _ in 0..SETUP_POLLS {
            self.check_present()?;
            if self.poll_idle()?.is_ready() {
                return self.check_present();
            }
        }
        Err(Error::Timeout(Phase::Idle))
    }
}

impl<R: Registers> Host for Controller<R> {
    fn present(&mut self) -> bool {
        if self.present {
            let level = self.regs.read32(GPIO_LEVEL);
            let raw = self.regs.read32(GPIO_RAW);
            self.present = (level | raw) & DETECT == 0;
        }
        self.present
    }

    fn poll_idle(&mut self) -> Result<Poll<()>, Error> {
        self.check_ready()?;
        if self.request != Request::Idle {
            return Err(Error::Invalidated);
        }
        self.raw()?;
        let now = self.regs.now_us();
        if self.idle_wait == IdleWait::Retry {
            if self
                .power_up_at
                .is_some_and(|start| now.wrapping_sub(start) >= POWER_UP_US)
            {
                return Err(Error::Timeout(Phase::PowerUp));
            }
            if now.wrapping_sub(self.phase_at) < RETRY_US {
                return Ok(Poll::Pending);
            }
        }
        if self.idle_status()? {
            self.idle_wait = IdleWait::None;
            return Ok(Poll::Ready(()));
        }
        let timeout = match self.idle_wait {
            IdleWait::StopBusy => STOP_BUSY_US,
            IdleWait::Busy => IDLE_US,
            _ => {
                self.phase_at = now;
                self.idle_wait = IdleWait::Busy;
                IDLE_US
            }
        };
        if now.wrapping_sub(self.phase_at) >= timeout {
            return Err(Error::Timeout(Phase::Idle));
        }
        Ok(Poll::Pending)
    }

    fn start(&mut self, command: Command) -> Result<(), Error> {
        if let Command::ReadMultiple(_, count) | Command::WriteMultiple(_, count) = command
            && !(2..=32).contains(&count)
        {
            return Err(Error::BadLength);
        }
        self.check_ready()?;
        self.check_present()?;
        let stopping = command == Command::StopTransmission;
        if stopping {
            if self.request != Request::StopPending || self.regs.read32(CMD) & START != 0 {
                return Err(Error::Invalidated);
            }
        } else if self.request != Request::Idle {
            return Err(Error::Invalidated);
        } else if !self.idle_status()? {
            if command != Command::Idle {
                return Err(Error::Invalidated);
            }
            // After re-enabling the identification clock, DAT0 can become
            // busy between the initial idle poll and submission of CMD0.
            self.wait_bootstrap_idle()?;
        }
        self.raw()?;
        // Clear just completion and FIFO-service events. A racing fault
        // stays visible to poll_response, including hardware lock errors.
        self.regs.write32(
            RINTSTS,
            COMMAND_DONE | TRANSFER_OVER | RX_REQUEST | TX_REQUEST,
        );
        if let Some(bytes) = command.read_bytes() {
            let block_size = u32::from(bytes.min(512));
            self.regs.write32(BLKSIZ, block_size);
            self.regs.write32(BYTCNT, u32::from(bytes));
        }
        self.phase_at = self.regs.now_us();
        self.idle_wait = IdleWait::None;
        if command == Command::OperatingCondition {
            self.power_up_at.get_or_insert(self.phase_at);
        }
        self.regs.write32(CMDARG, command.argument());
        self.regs.write32(CMD, command.word());
        self.request = Request::Response(command);
        Ok(())
    }

    fn poll_response(&mut self) -> Result<Poll<Response>, Error> {
        let Request::Response(command) = self.request else {
            return Err(Error::Invalidated);
        };
        let accepted = self.regs.read32(CMD) & START == 0;
        let raw = self.raw()?;
        if self.regs.now_us().wrapping_sub(self.phase_at) >= COMMAND_US {
            return Err(Error::Timeout(Phase::Response));
        }
        if !accepted || raw & COMMAND_DONE == 0 {
            return Ok(Poll::Pending);
        }
        let response = match command {
            Command::Idle => Response::NoResponse,
            Command::AllSendCid | Command::SendCsd(_) => {
                Response::Long(core::array::from_fn(|i| {
                    self.regs.read32(RESP0 + 4 * i as u32)
                }))
            }
            _ => Response::Short(self.regs.read32(RESP0)),
        };
        self.raw()?;
        self.regs.write32(RINTSTS, COMMAND_DONE);
        if command == Command::OperatingCondition {
            if matches!(response, Response::Short(ocr) if ocr & super::POWER_UP == 0) {
                self.phase_at = self.regs.now_us();
                self.idle_wait = IdleWait::Retry;
            } else {
                self.power_up_at = None;
            }
        }
        if command == Command::StopTransmission {
            self.phase_at = self.regs.now_us();
            self.idle_wait = IdleWait::StopBusy;
        }
        self.request = match command {
            #[cfg(any(feature = "audio-engine-output-irq", test))]
            Command::SendScr => Request::Read {
                words: 0,
                total: super::width::SCR_WORDS,
            },
            Command::Read(_) | Command::ReadMultiple(_, _) => Request::Read {
                words: 0,
                total: command.read_bytes().unwrap() / 4,
            },
            Command::Write(_) | Command::WriteMultiple(_, _) => Request::Write {
                words: 0,
                total: command.read_bytes().unwrap() / 4,
            },
            _ => Request::Idle,
        };
        Ok(Poll::Ready(response))
    }

    fn poll_data(&mut self) -> Result<Poll<Data>, Error> {
        let mut word = 0;
        let result = self.poll_data_words(1, 1, |value| word = value)?;
        Ok(result.map(|count| {
            if count == 0 {
                Data::Complete
            } else {
                Data::Word(word)
            }
        }))
    }

    fn poll_write(&mut self, data: &[u8; 512]) -> Result<Poll<()>, Error> {
        self.poll_write_bytes(data)
    }

    #[cfg(feature = "player")]
    fn poll_data_into(&mut self, out: &mut [u8]) -> Result<Poll<usize>, Error> {
        let room = out.len() / 4;
        let mut dst = out.chunks_exact_mut(4);
        #[cfg(feature = "audio-engine-output-irq")]
        let fast = self.fast_stream;
        #[cfg(not(feature = "audio-engine-output-irq"))]
        let fast = false;
        let burst = if fast { 32 } else { 16 };
        let start = if fast { self.regs.now_us() } else { 0 };
        let mut words = 0;
        for _ in 0..NATIVE_DATA_SLICE_POLLS {
            match self.poll_data_words(burst, room - words, |word| {
                dst.next().unwrap().copy_from_slice(&word.to_le_bytes());
            })? {
                Poll::Ready(0) => return Ok(Poll::Ready(0)),
                Poll::Ready(count) => words += count,
                Poll::Pending if words == 0 => return Ok(Poll::Pending),
                Poll::Pending => (),
            }
            // The full FIFO stalls the wire. In native mode, keep draining
            // across refills, then validate DTO on the next call after the tail.
            if !fast
                || words == room
                || matches!(self.request, Request::Read { words, total } if words == total)
                || self.regs.now_us().wrapping_sub(start) >= NATIVE_DATA_SLICE_US
            {
                break;
            }
        }
        Ok(Poll::Ready(words * 4))
    }

    fn finish_init(&mut self) -> Result<(), Error> {
        self.check_present()?;
        if !self.idle_status()? {
            return Err(Error::Timeout(Phase::Idle));
        }
        // 12 MHz for player, 4 MHz otherwise. Keep one-bit, default-speed signaling.
        self.set_clock(1)
    }

    fn abort(&mut self) {
        #[cfg(feature = "audio-engine-output-irq")]
        if self.defer_abort_reset {
            return;
        }
        #[cfg(any(feature = "audio-engine-output-irq", test))]
        if self.checked_retirement {
            let _ = self.power_off_checked();
            return;
        }
        self.power_off();
    }
}

impl<R: Registers> Controller<R> {
    fn finish_data(&mut self, total: u16) {
        // Multi-block commands leave the card in its data state until CMD12.
        self.request = if total <= 128 {
            Request::Idle
        } else {
            Request::StopPending
        };
    }

    pub(super) fn poll_write_bytes(&mut self, data: &[u8]) -> Result<Poll<()>, Error> {
        let Request::Write { mut words, total } = self.request else {
            return Err(Error::Invalidated);
        };
        if data.len() != usize::from(total) * 4 {
            return Err(Error::BadLength);
        }
        let raw = self.raw()?;
        let timeout = if total == 128 { DATA_US } else { PAIR_WRITE_US };
        if self.regs.now_us().wrapping_sub(self.phase_at) >= timeout {
            return Err(Error::Timeout(Phase::Data));
        }
        if words < total {
            if raw & TRANSFER_OVER != 0 {
                return Err(Error::BadLength);
            }
            // Amortize timer and card-detect reads for CMD25. Observe
            // each vacancy, without assuming the FIFO depth.
            let burst = if total == 128 { 1 } else { 16 };
            for _ in 0..burst {
                if words == total || self.regs.read32(STATUS) & FIFO_FULL != 0 {
                    break;
                }
                let offset = usize::from(words) * 4;
                let word = u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
                self.regs.write32(FIFO, word);
                words += 1;
            }
            self.request = Request::Write { words, total };
            self.raw()?;
            return Ok(Poll::Pending);
        }
        if raw & TRANSFER_OVER == 0 {
            return Ok(Poll::Pending);
        }
        let status = self.regs.read32(STATUS);
        if total == 128 && status & (DATA_BUSY | DATA_FSM_BUSY) != 0 {
            return Ok(Poll::Pending);
        }
        if status & FIFO_EMPTY == 0 {
            return Err(Error::BadLength);
        }
        self.raw()?;
        self.regs.write32(RINTSTS, TRANSFER_OVER | TX_REQUEST);
        self.raw()?;
        self.finish_data(total);
        Ok(Poll::Ready(()))
    }

    fn poll_data_words(
        &mut self,
        burst: usize,
        room: usize,
        mut consume: impl FnMut(u32),
    ) -> Result<Poll<usize>, Error> {
        let Request::Read { words, total } = self.request else {
            return Err(Error::Invalidated);
        };
        let status = self.regs.read32(STATUS);
        let raw = self.raw()?;
        if self.regs.now_us().wrapping_sub(self.phase_at) >= DATA_US {
            return Err(Error::Timeout(Phase::Data));
        }
        if status & FIFO_EMPTY == 0 {
            // STATUS reports the number of occupied entries in bits 29:17.
            // Retain the single-word read if a sample shows only !EMPTY.
            let count = (((status >> 17) & 0x1fff) as usize).clamp(1, burst);
            if count > room || count > usize::from(total - words) {
                return Err(Error::BadLength);
            }
            for _ in 0..count {
                consume(self.regs.read32(FIFO));
            }
            self.raw()?;
            self.request = Request::Read {
                words: words + count as u16,
                total,
            };
            return Ok(Poll::Ready(count));
        }
        if raw & TRANSFER_OVER != 0 {
            // DTO can cross the register interface after the first STATUS
            // sample. Re-sample the FIFO before judging length or completion.
            let final_status = self.regs.read32(STATUS);
            if final_status & FIFO_EMPTY == 0 || total <= 128 && final_status & DATA_FSM_BUSY != 0 {
                return Ok(Poll::Pending);
            }
            self.raw()?;
            if words != total {
                return Err(Error::BadLength);
            }
            self.regs.write32(RINTSTS, TRANSFER_OVER | RX_REQUEST);
            self.raw()?;
            self.finish_data(total);
            return Ok(Poll::Ready(0));
        }
        Ok(Poll::Pending)
    }
}

#[cfg(any(feature = "audio-engine-output-irq", test))]
impl<R: Registers> Controller<R> {
    pub(super) fn width_ctype(&mut self, four: bool, write: bool) -> Result<(), Error> {
        self.check_ready()?;
        self.check_present()?;
        self.raw()?;
        if self.request != Request::Idle || !self.idle_status()? {
            return Err(Error::Invalidated);
        }
        let expected = u32::from(four);
        if write {
            self.regs.write32(CTYPE, expected);
        }
        let actual = self.regs.read32(CTYPE);
        self.raw()?;
        self.check_present()?;
        if actual != expected {
            return Err(Error::Invalidated);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
