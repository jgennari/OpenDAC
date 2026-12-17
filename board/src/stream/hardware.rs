//! Polled I²S1 FIFO for the board's muted 48 kHz route.

pub use crate::panel_bus::Registers;

use super::{FIFO_WORDS, Fifo, Status};

/// Service at least this often with the full budget while transmitting.
/// Four stereo frames at 48 kHz cover about 83 microseconds.
pub const SERVICE_INTERVAL_US: u32 = 80;
/// An active FIFO must consume at least one word within a full FIFO interval.
pub const STALL_TIMEOUT_US: u32 = 334;
/// Covers the 10 ms fade and the queued PCM and silent tail.
pub const STOP_TIMEOUT_US: u32 = 12_000;

const BASE: u32 = 0x4003_0000;
const TXCR: u32 = BASE;
const CKR: u32 = BASE + 0x08;
const FIFOLR: u32 = BASE + 0x0c;
const DMACR: u32 = BASE + 0x10;
const INTCR: u32 = BASE + 0x14;
const INTSR: u32 = BASE + 0x18;
const XFER: u32 = BASE + 0x1c;
const CLR: u32 = BASE + 0x20;
const TXDR: u32 = BASE + 0x24;
const TX_CONFIG: u32 = 0x401f;
const CLOCK_CONFIG: u32 = 0x0003_3f3f;
const TX_LEVEL: u32 = 0x3f;
const FIFO_LEVELS: u32 = (TX_LEVEL << 24) | TX_LEVEL;
const DMA_ENABLES: u32 = (1 << 24) | (1 << 8);
const IRQ_ENABLES: u32 = (3 << 16) | 3;
const TX_UNDERRUN: u32 = 1 << 1;
const CLEAR_TX_UNDERRUN: u32 = 1 << 2;
const TX_START: u32 = 1;
const TX_CLEAR: u32 = 1;
const XFER_MASK: u32 = 7;
const CLEAR_MASK: u32 = 3;
const CLEANUP_POLLS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Configuration,
    Busy,
    Start,
    Stalled,
    StopDeadline,
    Halt,
    Clear,
    UnderrunClear,
}

/// Exclusive access to the I²S1 registers used by the existing muted route.
/// The caller owns clock and pad setup and keeps the codec muted and the
/// headphone amplifier off for the entire borrow. Register access and the
/// monotonic microsecond clock must return promptly.
pub struct I2s1<'a, R: Registers, C: FnMut() -> u32> {
    io: &'a mut R,
    now_us: C,
    dirty: bool,
    running: bool,
    expected_words: usize,
    last_progress: u32,
    stop_started: Option<u32>,
}

impl<'a, R: Registers, C: FnMut() -> u32> I2s1<'a, R, C> {
    /// Attach after configuring a clocked, idle, cleared I²S1 in the
    /// muted proof's 32-bit stereo TX format. This only reads registers.
    /// The clock may wrap modulo 2^32 microseconds.
    pub fn attach(io: &'a mut R, now_us: C) -> Result<Self, Error> {
        if io.read(TXCR) != TX_CONFIG || io.read(CKR) != CLOCK_CONFIG {
            return Err(Error::Configuration);
        }
        if io.read(XFER) & XFER_MASK != 0
            || io.read(CLR) & CLEAR_MASK != 0
            || io.read(FIFOLR) & FIFO_LEVELS != 0
            || io.read(DMACR) & DMA_ENABLES != 0
            || io.read(INTCR) & IRQ_ENABLES != 0
            || io.read(INTSR) & TX_UNDERRUN != 0
        {
            return Err(Error::Busy);
        }
        Ok(Self {
            io,
            now_us,
            dirty: false,
            running: false,
            expected_words: 0,
            last_progress: 0,
            stop_started: None,
        })
    }

    fn words(&mut self) -> usize {
        (self.io.read(FIFOLR) & TX_LEVEL) as usize
    }

    fn underrun(&mut self) -> bool {
        self.io.read(INTSR) & TX_UNDERRUN != 0
    }
}

impl<R: Registers, C: FnMut() -> u32> Fifo for I2s1<'_, R, C> {
    type Error = Error;

    fn status(&mut self) -> Result<Status, Error> {
        let words = self.words();
        let underrun = self.underrun();
        if self.running && !underrun && (1..=FIFO_WORDS).contains(&words) {
            let now = (self.now_us)();
            if words < self.expected_words {
                self.last_progress = now;
            } else if now.wrapping_sub(self.last_progress) >= STALL_TIMEOUT_US {
                return Err(Error::Stalled);
            }
            if let Some(started) = self.stop_started
                && now.wrapping_sub(started) >= STOP_TIMEOUT_US
            {
                return Err(Error::StopDeadline);
            }
        }
        self.expected_words = words;
        Ok(Status { words, underrun })
    }

    fn write_frame(&mut self, [left, right]: [u32; 2]) -> Result<(), Error> {
        self.dirty = true;
        self.io.write(TXDR, left);
        self.io.write(TXDR, right);
        self.expected_words += 2;
        Ok(())
    }

    fn start(&mut self) -> Result<(), Error> {
        self.dirty = true;
        self.io.write(XFER, TX_START);
        if self.io.read(XFER) & XFER_MASK != TX_START {
            return Err(Error::Start);
        }
        self.running = true;
        self.last_progress = (self.now_us)();
        Ok(())
    }

    fn request_stop(&mut self) {
        self.stop_started.get_or_insert_with(&mut self.now_us);
    }

    fn halt(&mut self) -> Result<(), Error> {
        if !self.dirty {
            return Ok(());
        }
        self.io.write(XFER, 0);
        if self.io.read(XFER) & XFER_MASK != 0 {
            return Err(Error::Halt);
        }
        self.running = false;

        // Let a pending clear finish when abort is retried after a timeout.
        if self.io.read(CLR) & TX_CLEAR == 0 {
            self.io.write(CLR, TX_CLEAR);
        }
        if !(0..CLEANUP_POLLS).any(|_| self.io.read(CLR) & CLEAR_MASK == 0 && self.words() == 0) {
            return Err(Error::Clear);
        }

        self.io.write(INTCR, CLEAR_TX_UNDERRUN);
        if self.underrun() {
            return Err(Error::UnderrunClear);
        }
        self.dirty = false;
        self.expected_words = 0;
        self.stop_started = None;
        Ok(())
    }
}

impl<R: Registers, C: FnMut() -> u32> Drop for I2s1<'_, R, C> {
    fn drop(&mut self) {
        let _ = self.halt();
    }
}

#[cfg(test)]
mod tests;
