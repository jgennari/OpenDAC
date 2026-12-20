//! Control-bus shutdown of an already running, independently isolated PCM path.

use super::{ADDRESS, POWER, Transfer, selector, write_packet};

const PCM_CONTROL: u32 = 0x090003;
const PCM_MUTE: u8 = 0x03;
const STATUS_1: u32 = 0x0f0000;
const MASK_1: u32 = 0x0f0010;
const PDN_HP: u8 = 0x10;
const PDN_DSD: u8 = 0x20;
const PDN_ASP: u8 = 0x40;
const PDN_XSP: u8 = 0x80;
const PDN_DONE: u8 = 0x01;
const CLOCK_ERRORS: u8 = 0x0a;
const MUTE_US: u32 = 150_000;
const PDN_GUARD_US: u32 = 8_000;
const POLL_INTERVAL_US: u32 = 1_000;
const POLL_SAMPLES: usize = 101;

/// Exclusive access to the codec and its read-to-clear status registers.
/// Every call must return within a backend-defined bound. PCM clocks and
/// supplies must remain available throughout the attempt.
pub trait Io {
    type Error;

    /// Confirm that independent output isolation is already engaged and will
    /// persist through codec or bus failure. Return an error if unverified.
    fn verify_output_isolated(&mut self) -> Result<(), Self::Error>;

    /// Send the entire payload to the seven-bit address and check all ACKs.
    fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), Self::Error>;

    /// Receive one fresh byte. Report incomplete or failed transfers.
    fn read_one(&mut self, address: u8) -> Result<u8, Self::Error>;

    /// Return success only after at least this many calibrated microseconds.
    fn wait_us(&mut self, minimum_us: u32) -> Result<(), Self::Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ready,
    PcmDown,
    Fault,
}

/// Last completed checkpoint during a shutdown attempt.
/// These observations describe the attempt. Recovery requires fresh evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Unverified,
    Isolated,
    MuteSettled,
    HeadphonesDown,
    AspDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error<E> {
    InvalidState(State),
    Isolation(E),
    Bus {
        transfer: Transfer,
        source: E,
    },
    Wait {
        minimum_us: u32,
        source: E,
    },
    RegisterMismatch {
        register: u32,
        mask: u8,
        expected: u8,
        actual: u8,
    },
    ClockFault(u8),
    StalePdnDone,
    PdnDoneTimeout,
}

/// Single-use executor for PCM playback with HP and ASP powered and DSD and XSP down.
/// The caller keeps ownership of clocks, rails and reset. A failed attempt may
/// have partially applied its last operation and requires independent recovery.
pub struct Shutdown<I> {
    io: I,
    state: State,
    progress: Progress,
}

impl<I: Io> Shutdown<I> {
    pub const fn new(io: I) -> Self {
        Self {
            io,
            state: State::Ready,
            progress: Progress::Unverified,
        }
    }

    pub const fn state(&self) -> State {
        self.state
    }

    pub const fn progress(&self) -> Progress {
        self.progress
    }

    /// Verify isolation, hold PCM mute, then shut down HP followed by ASP.
    /// Success confirms HP and ASP power-down. PCM stays muted, and the board
    /// shutdown policy retains control of Class H mode, supplies and reset.
    /// PDN_DONE polling is capped at 101 reads and 100 interval waits.
    pub fn run(&mut self) -> Result<(), Error<I::Error>> {
        if self.state != State::Ready {
            return Err(Error::InvalidState(self.state));
        }
        self.state = State::Fault;
        self.run_sequence()?;
        self.state = State::PcmDown;
        Ok(())
    }

    fn run_sequence(&mut self) -> Result<(), Error<I::Error>> {
        self.io.verify_output_isolated().map_err(Error::Isolation)?;
        self.progress = Progress::Isolated;
        self.check(0x010000, 0xff, 0x43)?;
        self.check(0x010001, 0xff, 0x13)?;
        self.check(0x010002, 0xf0, 0x10)?;
        let power = self.read(POWER)?;
        Self::check_value(
            POWER,
            PDN_HP | PDN_ASP | PDN_DSD | PDN_XSP,
            PDN_DSD | PDN_XSP,
            power,
        )?;

        // DS1155F2 §5.8.1 pop-free settings. These writes require ACK.
        self.write(0x010010, 0x99)?;
        self.write(0x080046, 0x21)?;
        let pcm = self.read(PCM_CONTROL)?;
        self.write_verified(PCM_CONTROL, pcm | PCM_MUTE)?;
        self.wait(MUTE_US)?;
        self.progress = Progress::MuteSettled;

        let mask = self.read(MASK_1)?;
        self.write_verified(MASK_1, mask & !PDN_DONE)?;
        // Discard old sticky status, then require a clean PDN_DONE baseline.
        self.status()?;
        if self.status()? & PDN_DONE != 0 {
            return Err(Error::StalePdnDone);
        }
        self.check(PCM_CONTROL, PCM_MUTE, PCM_MUTE)?;
        // Reject a changed power state before writing the saved byte back.
        self.check(POWER, 0xff, power)?;
        let hp_down = power | PDN_HP;
        self.write_verified(POWER, hp_down)?;
        self.wait(PDN_GUARD_US)?;
        self.poll_pdn_done()?;

        self.check(PCM_CONTROL, PCM_MUTE, PCM_MUTE)?;
        self.check(POWER, 0xff, hp_down)?;
        self.progress = Progress::HeadphonesDown;
        self.write_verified(POWER, hp_down | PDN_ASP)?;
        self.progress = Progress::AspDown;
        self.write_verified(MASK_1, mask)
    }

    fn poll_pdn_done(&mut self) -> Result<(), Error<I::Error>> {
        for sample in 0..POLL_SAMPLES {
            if sample > 0 {
                self.wait(POLL_INTERVAL_US)?;
            }
            if self.status()? & PDN_DONE != 0 {
                return Ok(());
            }
        }
        Err(Error::PdnDoneTimeout)
    }

    fn status(&mut self) -> Result<u8, Error<I::Error>> {
        let status = self.read(STATUS_1)?;
        if status & CLOCK_ERRORS != 0 {
            return Err(Error::ClockFault(status));
        }
        Ok(status)
    }

    fn check_value(
        register: u32,
        mask: u8,
        expected: u8,
        actual: u8,
    ) -> Result<(), Error<I::Error>> {
        if actual & mask != expected {
            return Err(Error::RegisterMismatch {
                register,
                mask,
                expected,
                actual,
            });
        }
        Ok(())
    }

    fn check(&mut self, register: u32, mask: u8, expected: u8) -> Result<(), Error<I::Error>> {
        Self::check_value(register, mask, expected, self.read(register)?)
    }

    fn write_verified(&mut self, register: u32, value: u8) -> Result<(), Error<I::Error>> {
        self.write(register, value)?;
        self.check(register, 0xff, value)
    }

    fn read(&mut self, register: u32) -> Result<u8, Error<I::Error>> {
        let select = selector(register);
        self.io
            .write(ADDRESS, &select)
            .map_err(|source| Error::Bus {
                transfer: Transfer::Select(select),
                source,
            })?;
        self.io.read_one(ADDRESS).map_err(|source| Error::Bus {
            transfer: Transfer::ReadOne,
            source,
        })
    }

    fn write(&mut self, register: u32, value: u8) -> Result<(), Error<I::Error>> {
        let bytes = write_packet(register, value);
        self.io.write(ADDRESS, &bytes).map_err(|source| Error::Bus {
            transfer: Transfer::Write(bytes),
            source,
        })
    }

    fn wait(&mut self, minimum_us: u32) -> Result<(), Error<I::Error>> {
        self.io
            .wait_us(minimum_us)
            .map_err(|source| Error::Wait { minimum_us, source })
    }
}

#[cfg(test)]
mod tests;
