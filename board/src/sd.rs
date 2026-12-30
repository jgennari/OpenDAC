//! Native SD memory with single- and batched-sector transfers.

mod controller;
#[cfg(any(feature = "audio-engine-output-irq", test))]
mod poll_batch;
#[cfg(any(feature = "audio-engine-output-irq", test))]
mod width;

pub use controller::{Controller, NATIVE_LIMITS, Registers};
#[cfg(any(feature = "audio-engine-output-irq", test))]
pub use poll_batch::BatchReader;

use crate::fat::BlockDevice;
use core::{cell::Cell, task::Poll};

const IF_COND: u32 = 0x1aa;
const VOLTAGE: u32 = 0x00ff_8000;
const HIGH_CAPACITY: u32 = 1 << 30;
const POWER_UP: u32 = 1 << 31;
const APP_CMD: u32 = 1 << 5;

/// Closed set of requests. Data commands use sector addresses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Idle,
    InterfaceCondition,
    App,
    #[cfg(any(feature = "audio-engine-output-irq", test))]
    AppSelected(u16),
    #[cfg(any(feature = "audio-engine-output-irq", test))]
    SendScr,
    #[cfg(any(feature = "audio-engine-output-irq", test))]
    SetBusWidth(bool),
    OperatingCondition,
    AllSendCid,
    SendRca,
    SendCsd(u16),
    Select(u16),
    Status(u16),
    Read(u32),
    Write(u32),
    ReadMultiple(u32, u8),
    WriteMultiple(u32, u8),
    StopTransmission,
}

impl Command {
    /// Controller CMD register image for the modeled hold-register configuration.
    /// Bit 16 in stock's internal CMD7 descriptor is a software busy flag.
    pub const fn word(self) -> u32 {
        const START_HOLD: u32 = 0xa000_0000;
        const WAIT: u32 = 1 << 13;
        const SHORT: u32 = WAIT | (1 << 6);
        const CRC: u32 = SHORT | (1 << 8);
        const LONG: u32 = CRC | (1 << 7);
        START_HOLD
            | match self {
                Self::Idle => (1 << 15) | (1 << 8),
                Self::InterfaceCondition => CRC | 8,
                Self::App => CRC | 55,
                #[cfg(any(feature = "audio-engine-output-irq", test))]
                Self::AppSelected(_) => CRC | 55,
                #[cfg(any(feature = "audio-engine-output-irq", test))]
                Self::SendScr => CRC | (1 << 9) | 51,
                #[cfg(any(feature = "audio-engine-output-irq", test))]
                Self::SetBusWidth(_) => CRC | 6,
                Self::OperatingCondition => SHORT | 41,
                Self::AllSendCid => LONG | 2,
                Self::SendRca => CRC | 3,
                Self::SendCsd(_) => LONG | 9,
                Self::Select(_) => CRC | 7,
                Self::Status(_) => CRC | 13,
                Self::Read(_) => CRC | (1 << 9) | 17,
                Self::Write(_) => CRC | (1 << 9) | (1 << 10) | 24,
                Self::ReadMultiple(_, _) => CRC | (1 << 9) | 18,
                Self::WriteMultiple(_, _) => CRC | (1 << 9) | (1 << 10) | 25,
                // STOP_ABORT_CMD, with WAIT_PRVDATA_COMPLETE cleared.
                Self::StopTransmission => (1 << 14) | (1 << 8) | (1 << 6) | 12,
            }
    }

    pub const fn argument(self) -> u32 {
        match self {
            Self::InterfaceCondition => IF_COND,
            #[cfg(any(feature = "audio-engine-output-irq", test))]
            Self::AppSelected(rca) => (rca as u32) << 16,
            #[cfg(any(feature = "audio-engine-output-irq", test))]
            Self::SetBusWidth(four) => (four as u32) << 1,
            Self::OperatingCondition => HIGH_CAPACITY | VOLTAGE,
            Self::SendCsd(rca) | Self::Select(rca) | Self::Status(rca) => (rca as u32) << 16,
            Self::Read(lba)
            | Self::Write(lba)
            | Self::ReadMultiple(lba, _)
            | Self::WriteMultiple(lba, _) => lba,
            _ => 0,
        }
    }

    /// BYTCNT for requests with a data phase. Sector commands use BLKSIZ=512.
    pub const fn read_bytes(self) -> Option<u16> {
        match self {
            #[cfg(any(feature = "audio-engine-output-irq", test))]
            Self::SendScr => Some(width::SCR_BYTES as u16),
            Self::Read(_) | Self::Write(_) => Some(512),
            Self::ReadMultiple(_, sectors) | Self::WriteMultiple(_, sectors) => {
                (sectors as u16).checked_mul(512)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Response {
    NoResponse,
    Short(u32),
    /// RESP0 through RESP3, least significant word first.
    Long([u32; 4]),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Data {
    Word(u32),
    /// Transfer over, FIFO drained and final error flags checked.
    Complete,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Idle,
    Response,
    PowerUp,
    Data,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Removed,
    Invalidated,
    Timeout(Phase),
    /// Controller errors, including response and data CRC failures.
    Controller(u32),
    BadResponse(Command),
    CardStatus(u32),
    UnsupportedCard,
    InvalidCsd,
    OutOfRange,
    WriteProtected,
    BadLength,
    /// A cooperative batch owns the controller until completion or cancellation.
    BatchInProgress,
    /// Invalid SCR or inadequate sector evidence for a bus-width change.
    WidthValidation,
}

/// Each method must return promptly. Report controller faults even if completion
/// is also signaled. Polls yield while awaiting a command or data phase.
pub trait Host {
    /// False on absence or any latched media change since setup.
    fn present(&mut self) -> bool;
    /// Check command availability and DAT0 busy (including after CMD7).
    fn poll_idle(&mut self) -> Result<Poll<()>, Error>;
    /// Begin one request with fresh status and an empty receive FIFO.
    fn start(&mut self, command: Command) -> Result<(), Error>;
    /// Wait for command acceptance and command done, including for CMD0.
    fn poll_response(&mut self) -> Result<Poll<Response>, Error>;
    /// Drain even the tail below the receive watermark before reporting Complete.
    fn poll_data(&mut self) -> Result<Poll<Data>, Error>;
    /// Supply remaining words, then wait for data transfer completion.
    fn poll_write(&mut self, _data: &[u8; 512]) -> Result<Poll<()>, Error> {
        Err(Error::Invalidated)
    }
    /// Drain available words into the unpublished sector. Ready(0) marks
    /// completion and a positive count is the number of bytes copied.
    /// Once data is available, a host may drain refills in a bounded slice.
    fn poll_data_into(&mut self, out: &mut [u8]) -> Result<Poll<usize>, Error> {
        match self.poll_data()? {
            Poll::Pending => Ok(Poll::Pending),
            Poll::Ready(Data::Complete) => Ok(Poll::Ready(0)),
            Poll::Ready(Data::Word(word)) => {
                *out.first_chunk_mut::<4>().ok_or(Error::BadLength)? = word.to_le_bytes();
                Ok(Poll::Ready(4))
            }
        }
    }
    /// Apply host-side transfer settings after the card enters transfer state.
    fn finish_init(&mut self) -> Result<(), Error> {
        Ok(())
    }
    /// Discard local transaction state on failure. No further card commands.
    fn abort(&mut self);
}

impl<H: Host + ?Sized> Host for &mut H {
    fn present(&mut self) -> bool {
        (**self).present()
    }
    fn poll_idle(&mut self) -> Result<Poll<()>, Error> {
        (**self).poll_idle()
    }
    fn start(&mut self, command: Command) -> Result<(), Error> {
        (**self).start(command)
    }
    fn poll_response(&mut self) -> Result<Poll<Response>, Error> {
        (**self).poll_response()
    }
    fn poll_data(&mut self) -> Result<Poll<Data>, Error> {
        (**self).poll_data()
    }
    fn poll_write(&mut self, data: &[u8; 512]) -> Result<Poll<()>, Error> {
        (**self).poll_write(data)
    }
    fn poll_data_into(&mut self, out: &mut [u8]) -> Result<Poll<usize>, Error> {
        (**self).poll_data_into(out)
    }
    fn finish_init(&mut self) -> Result<(), Error> {
        (**self).finish_init()
    }
    fn abort(&mut self) {
        (**self).abort();
    }
}

/// Iteration budgets, independent of any timer or assumed CPU speed.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Per idle wait, response, data word or final completion.
    pub polls: u32,
    /// Maximum number of CMD55 / ACMD41 pairs.
    pub attempts: u16,
}

/// Only published after selection and transfer-state verification. After a
/// transport failure, drop the card and prepare the host again before opening.
pub struct OwnedCard<H> {
    host: H,
    cid: [u32; 4],
    sectors: u64,
    polls: u32,
    rca: u16,
    #[cfg(any(feature = "audio-engine-output-irq", test))]
    wide: bool,
    write_protected: bool,
}

pub type Card<'a, H> = OwnedCard<&'a mut H>;

impl<'a, H: Host> OwnedCard<&'a mut H> {
    /// Requires a prepared native one-bit host at identification speed.
    pub fn init(host: &'a mut H, limits: Limits) -> Result<Self, Error> {
        Self::init_owned(host, limits).map_err(|(error, _)| error)
    }
}

impl<H: Host> OwnedCard<H> {
    /// Takes a prepared host. A failed initialization returns the aborted host.
    #[inline(never)]
    pub fn init_owned(host: H, limits: Limits) -> Result<Self, (Error, H)> {
        let mut card = Self {
            host,
            cid: [0; 4],
            sectors: 0,
            polls: limits.polls,
            rca: 0,
            #[cfg(any(feature = "audio-engine-output-irq", test))]
            wide: false,
            write_protected: false,
        };
        match card.identify(limits.attempts) {
            Ok(sectors) => {
                card.sectors = sectors;
                Ok(card)
            }
            Err(error) => {
                card.host.abort();
                Err((error, card.host))
            }
        }
    }

    /// End this handle and recover the host, for example to power the slot off.
    pub fn into_host(self) -> H {
        self.host
    }

    fn ensure_present(&mut self) -> Result<(), Error> {
        if self.host.present() {
            Ok(())
        } else {
            Err(Error::Removed)
        }
    }

    fn invalidate(&mut self) {
        self.sectors = 0;
        self.host.abort();
    }

    fn wait<T>(
        &mut self,
        phase: Phase,
        mut poll: impl FnMut(&mut H) -> Result<Poll<T>, Error>,
    ) -> Result<T, Error> {
        for _ in 0..self.polls {
            self.ensure_present()?;
            let result = poll(&mut self.host);
            self.ensure_present()?;
            if let Poll::Ready(value) = result? {
                return Ok(value);
            }
        }
        Err(Error::Timeout(phase))
    }

    fn command(&mut self, cmd: Command) -> Result<Response, Error> {
        self.wait(Phase::Idle, H::poll_idle)?;
        self.host.start(cmd)?;
        self.wait(Phase::Response, H::poll_response)
    }

    fn short(&mut self, cmd: Command) -> Result<u32, Error> {
        match self.command(cmd)? {
            Response::Short(value) => Ok(value),
            _ => Err(Error::BadResponse(cmd)),
        }
    }

    fn r1(&mut self, cmd: Command) -> Result<u32, Error> {
        Self::checked_r1(self.command(cmd)?, cmd)
    }

    fn checked_r1(response: Response, cmd: Command) -> Result<u32, Error> {
        let Response::Short(status) = response else {
            return Err(Error::BadResponse(cmd));
        };
        // Bits 31:19 include CARD_IS_LOCKED. Also reject CSD overwrite,
        // WP erase skip, erase reset, switch error and AKE sequence error.
        if status & 0xfff9_a088 != 0 {
            return Err(Error::CardStatus(status));
        }
        Ok(status)
    }

    fn check_transfer_status(status: u32) -> Result<(), Error> {
        if (status >> 9) & 0xf != 4 || status & (1 << 8) == 0 {
            return Err(Error::CardStatus(status));
        }
        Ok(())
    }

    fn power_up(&mut self, attempts: u16) -> Result<(), Error> {
        for _ in 0..attempts {
            if self.r1(Command::App)? & APP_CMD == 0 {
                return Err(Error::BadResponse(Command::App));
            }
            let ocr = self.short(Command::OperatingCondition)?;
            if ocr & POWER_UP != 0 {
                // No byte addressing or 1.8 V switch in this profile.
                if ocr & HIGH_CAPACITY == 0 || ocr & VOLTAGE == 0 || ocr & (1 << 24) != 0 {
                    return Err(Error::UnsupportedCard);
                }
                return Ok(());
            }
        }
        Err(Error::Timeout(Phase::PowerUp))
    }

    fn identify(&mut self, attempts: u16) -> Result<u64, Error> {
        if self.command(Command::Idle)? != Response::NoResponse {
            return Err(Error::BadResponse(Command::Idle));
        }
        if self.short(Command::InterfaceCondition)? & 0xfff != IF_COND {
            return Err(Error::BadResponse(Command::InterfaceCondition));
        }
        self.power_up(attempts)?;
        match self.command(Command::AllSendCid)? {
            Response::Long(cid) if cid != [0; 4] && cid != [u32::MAX; 4] => self.cid = cid,
            _ => return Err(Error::BadResponse(Command::AllSendCid)),
        }
        let r6 = self.short(Command::SendRca)?;
        let rca = (r6 >> 16) as u16;
        if rca == 0 || r6 & 0xe000 != 0 {
            return Err(Error::BadResponse(Command::SendRca));
        }
        let Response::Long(csd) = self.command(Command::SendCsd(rca))? else {
            return Err(Error::BadResponse(Command::SendCsd(rca)));
        };
        let sectors = capacity(csd)?;
        self.write_protected = csd[0] & 0x3000 != 0;
        self.rca = rca;
        self.r1(Command::Select(rca))?;
        // The idle wait before CMD13 covers CMD7's R1b busy period.
        let status = self.r1(Command::Status(rca))?;
        let transfer_state = (status >> 9) & 0xf == 4;
        let ready_for_data = status & (1 << 8) != 0;
        if !transfer_state || !ready_for_data {
            return Err(Error::CardStatus(status));
        }
        self.ensure_present()?;
        let result = self.host.finish_init();
        self.ensure_present()?;
        result?;
        Ok(sectors)
    }

    fn receive_bytes(&mut self, sector: &mut [u8]) -> Result<(), Error> {
        let mut filled = 0;
        loop {
            let n = self.wait(Phase::Data, |host| {
                host.poll_data_into(&mut sector[filled..])
            })?;
            if n == 0 {
                if filled != sector.len() {
                    return Err(Error::BadLength);
                }
                break;
            }
            if n > sector.len() - filled || n % 4 != 0 {
                return Err(Error::BadLength);
            }
            filled += n;
        }
        Ok(())
    }

    fn receive(&mut self, lba: u32, out: &mut [u8; 512]) -> Result<(), Error> {
        self.r1(Command::Read(lba))?;
        let mut sector = [0; 512];
        #[cfg(feature = "player")]
        self.receive_bytes(&mut sector)?;
        #[cfg(not(feature = "player"))]
        {
            for bytes in sector.chunks_exact_mut(4) {
                let Data::Word(word) = self.wait(Phase::Data, H::poll_data)? else {
                    return Err(Error::BadLength);
                };
                bytes.copy_from_slice(&word.to_le_bytes());
            }
            if self.wait(Phase::Data, H::poll_data)? != Data::Complete {
                return Err(Error::BadLength);
            }
        }
        *out = sector;
        Ok(())
    }

    pub fn write_protected(&self) -> bool {
        self.write_protected
    }

    /// Synchronous, checked single-sector physical write. A failed transfer
    /// invalidates this handle because the card's contents may be uncertain.
    pub fn write_sector(&mut self, lba: u64, data: &[u8; 512]) -> Result<(), Error> {
        if self.sectors == 0 {
            return Err(Error::Invalidated);
        }
        if lba >= self.sectors {
            return Err(Error::OutOfRange);
        }
        if self.write_protected {
            return Err(Error::WriteProtected);
        }
        let lba = u32::try_from(lba).map_err(|_| Error::OutOfRange)?;
        let result = (|| {
            self.r1(Command::Write(lba))?;
            self.wait(Phase::Data, |host| host.poll_write(data))?;
            Self::check_transfer_status(self.r1(Command::Status(self.rca))?)
        })();
        if result.is_err() {
            self.invalidate();
        }
        result
    }
}

fn capacity([_, resp1, resp2, resp3]: [u32; 4]) -> Result<u64, Error> {
    // CSD v2, READ_BL_LEN = 9. C_SIZE spans bits 69:48.
    if resp3 >> 30 != 1 || (resp2 >> 16) & 0xf != 9 {
        return Err(Error::InvalidCsd);
    }
    let size = ((resp2 & 0x3f) << 16) | (resp1 >> 16);
    let sectors = (u64::from(size) + 1) << 10;
    // Reject a claimed high-capacity card at or below 2 GiB.
    if sectors <= 1 << 22 {
        return Err(Error::InvalidCsd);
    }
    Ok(sectors)
}

impl<H: Host> BlockDevice for OwnedCard<H> {
    type Error = Error;

    fn cache_id(&self) -> Option<[u32; 4]> {
        (self.sectors != 0).then_some(self.cid)
    }

    fn cache_writable(&self) -> bool {
        !self.write_protected()
    }
    fn cache_write(&mut self, lba: u64, data: &[u8; 512]) -> bool {
        self.write_sector(lba, data).is_ok()
    }

    fn sectors(&self) -> u64 {
        self.sectors
    }

    fn check_media(&mut self) -> Result<(), Error> {
        if self.sectors == 0 {
            return Err(Error::Invalidated);
        }
        self.ensure_present().inspect_err(|_| self.invalidate())
    }

    /// Leaves out unchanged on every error. Only a caller range error permits reuse.
    fn read_sector(&mut self, lba: u64, out: &mut [u8; 512]) -> Result<(), Error> {
        if self.sectors == 0 {
            return Err(Error::Invalidated);
        }
        if lba >= self.sectors {
            return Err(Error::OutOfRange);
        }
        // CSD v2 represents at most 2^32 sectors.
        let lba = u32::try_from(lba).map_err(|_| Error::OutOfRange)?;
        if let Err(error) = self.receive(lba, out) {
            self.invalidate();
            return Err(error);
        }
        Ok(())
    }
}

impl<R: Registers> OwnedCard<Controller<R>> {
    /// Read one or two contiguous sectors. The destination is published only
    /// after data and card completion have both been checked.
    pub fn read_sectors(&mut self, lba: u64, data: &mut [[u8; 512]]) -> Result<(), Error> {
        if let [sector] = data {
            return self.read_sector(lba, sector);
        }
        if data.len() != 2 {
            return Err(Error::BadLength);
        }
        let mut staged = [[0; 512]; 2];
        self.read_batch(lba, &mut staged)?;
        data.copy_from_slice(&staged);
        Ok(())
    }

    /// Read one through 32 contiguous sectors directly into caller memory.
    /// Discard the full destination if this returns an error.
    pub fn read_batch(&mut self, lba: u64, data: &mut [[u8; 512]]) -> Result<(), Error> {
        if let [sector] = data {
            return self.read_sector(lba, sector);
        }
        let lba = self.batch_address(lba, data.len())?;
        let result = (|| {
            self.r1(Command::ReadMultiple(lba, data.len() as u8))?;
            self.receive_bytes(data.as_flattened_mut())?;
            self.stop_multiple()
        })();
        result.inspect_err(|_| self.invalidate())
    }

    /// Write one through 32 contiguous sectors. A failed transaction can have
    /// modified media and requires a fresh card session.
    pub fn write_sectors(&mut self, lba: u64, data: &[[u8; 512]]) -> Result<(), Error> {
        if let [sector] = data {
            return self.write_sector(lba, sector);
        }
        let lba = self.batch_address(lba, data.len())?;
        if self.write_protected {
            return Err(Error::WriteProtected);
        }
        let result = (|| {
            self.r1(Command::WriteMultiple(lba, data.len() as u8))?;
            self.wait(Phase::Data, |host| {
                host.poll_write_bytes(data.as_flattened())
            })?;
            self.stop_multiple()
        })();
        result.inspect_err(|_| self.invalidate())
    }

    fn batch_address(&self, lba: u64, len: usize) -> Result<u32, Error> {
        if self.sectors == 0 {
            return Err(Error::Invalidated);
        }
        if !(1..=32).contains(&len) {
            return Err(Error::BadLength);
        }
        if lba
            .checked_add(len as u64 - 1)
            .is_none_or(|last| last >= self.sectors)
        {
            return Err(Error::OutOfRange);
        }
        u32::try_from(lba).map_err(|_| Error::OutOfRange)
    }

    fn stop_multiple(&mut self) -> Result<(), Error> {
        self.host.start(Command::StopTransmission)?;
        let response = self.wait(Phase::Response, Controller::poll_response)?;
        Self::checked_r1(response, Command::StopTransmission)?;
        // CMD13 goes through the normal idle wait, including the R1b DAT0 busy.
        Self::check_transfer_status(self.r1(Command::Status(self.rca))?)
    }
}

#[cfg(feature = "audio-engine-output-irq")]
impl<R: Registers> OwnedCard<Controller<R>> {
    /// Keep the shared SD reset deasserted while SDMMC1 is in use.
    /// Invalidation still blocks card I/O. The caller must finish the
    /// removable session after releasing the SDMMC1 owner.
    pub fn defer_abort_reset(&mut self) {
        self.host.defer_abort_reset();
    }

    /// Sample the sticky GPIO detect even after media I/O was invalidated.
    pub fn removal_detected(&mut self) -> bool {
        !self.host.present()
    }

    pub fn start_removable(&mut self) -> Result<(), Error> {
        self.start_fast_io()?;
        self.enable_wide().map(|_| ())
    }

    pub fn bus_width(&self) -> u8 {
        if self.wide { 4 } else { 1 }
    }

    pub fn finish_removable(mut self) -> Result<(), Error> {
        // Invalidated and removed cards must receive no more commands.
        let restored = if self.wide && self.sectors != 0 {
            self.restore_narrow()
        } else {
            Ok(())
        };
        self.host.power_off_checked()?;
        match restored {
            Err(Error::Removed) => Ok(()),
            other => other,
        }
    }

    /// Switch an initialized, idle SD session to the native 24 MHz clock.
    pub fn start_fast_io(&mut self) -> Result<(), Error> {
        self.check_media()?;
        self.host
            .start_fast_stream()
            .inspect_err(|_| self.invalidate())
    }
}

/// Result of a sector read through the opt-in native playback adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamingError {
    /// Retry the same sector. No bytes have been published.
    Pending,
    Sd(Error),
}

/// Mount and identify the file synchronously while audio is idle. Native
/// playback then switches this adapter to bounded CMD17 phase polling.
/// The caller serializes foreground requests to the controller.
pub struct StreamingCard<H> {
    card: OwnedCard<H>,
    streaming: Cell<bool>,
    read: Option<SectorRead>,
    sector: [u8; 512],
}

#[cfg(feature = "audio-engine-output-irq")]
impl<R: Registers> StreamingCard<Controller<R>> {
    pub fn finish_removable(mut self) -> Result<(), Error> {
        // The per-phase countdown and controller deadlines bound this drain.
        while let Err(StreamingError::Pending) = self.retire_read() {}
        self.card.finish_removable()
    }

    /// Select the 24 MHz native playback clock and bounded CMD17 polling.
    /// Call once after synchronous metadata reads and before the first
    /// native source read. A clock setup failure invalidates the mount.
    pub fn start_native_streaming(&mut self) -> Result<(), Error> {
        if self.streaming.get() || self.card.sectors == 0 {
            return Err(Error::Invalidated);
        }
        self.card.start_fast_io()?;
        self.enable_streaming();
        Ok(())
    }
}

struct SectorRead {
    lba: u32,
    phase: ReadPhase,
    polls: u32,
    filled: usize,
}

#[derive(Clone, Copy)]
enum ReadPhase {
    Idle,
    Response,
    Data,
}

impl ReadPhase {
    fn timeout(self) -> Error {
        Error::Timeout(match self {
            Self::Idle => Phase::Idle,
            Self::Response => Phase::Response,
            Self::Data => Phase::Data,
        })
    }
}

impl<H: Host> StreamingCard<H> {
    pub fn new(card: OwnedCard<H>) -> Self {
        Self {
            card,
            streaming: Cell::new(false),
            read: None,
            sector: [0; 512],
        }
    }

    #[cfg(any(feature = "player", not(target_arch = "arm")))]
    pub(crate) fn enable_streaming(&self) {
        self.streaming.set(true);
    }

    /// Invalidate the card and abort any in-flight read before returning the
    /// host. For the native controller this also powers off SDMMC0.
    pub fn shutdown(mut self) -> H {
        if self.card.sectors != 0 {
            self.card.invalidate();
        }
        self.card.into_host()
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub fn pending_lba(&self) -> Option<u64> {
        self.read.as_ref().map(|read| u64::from(read.lba))
    }

    /// Finish a canceled browse read before issuing a different CMD17.
    #[cfg(feature = "audio-engine-output-irq")]
    pub fn retire_read(&mut self) -> Result<(), StreamingError> {
        let Some(read) = self.read.take() else {
            return Ok(());
        };
        self.poll_sector(read)
    }

    fn poll_sector(&mut self, mut read: SectorRead) -> Result<(), StreamingError> {
        match self.poll_read(&mut read) {
            Ok(Poll::Ready(())) => Ok(()),
            Ok(Poll::Pending) => {
                self.read = Some(read);
                Err(StreamingError::Pending)
            }
            Err(error) => {
                self.card.invalidate();
                Err(StreamingError::Sd(error))
            }
        }
    }

    fn poll_read(&mut self, read: &mut SectorRead) -> Result<Poll<()>, Error> {
        if read.polls == 0 {
            return Err(read.phase.timeout());
        }
        self.card.ensure_present()?;
        let result = match read.phase {
            ReadPhase::Idle => self.card.host.poll_idle().map(|poll| poll.map(|()| 0)),
            ReadPhase::Response => self.card.host.poll_response().and_then(|poll| match poll {
                Poll::Ready(response) => {
                    OwnedCard::<H>::checked_r1(response, Command::Read(read.lba))?;
                    Ok(Poll::Ready(0))
                }
                Poll::Pending => Ok(Poll::Pending),
            }),
            ReadPhase::Data => self
                .card
                .host
                .poll_data_into(&mut self.sector[read.filled..]),
        };
        self.card.ensure_present()?;
        let Poll::Ready(count) = result? else {
            read.polls -= 1;
            if read.polls == 0 {
                return Err(read.phase.timeout());
            }
            return Ok(Poll::Pending);
        };

        match read.phase {
            ReadPhase::Idle => {
                self.card.host.start(Command::Read(read.lba))?;
                read.phase = ReadPhase::Response;
            }
            ReadPhase::Response => read.phase = ReadPhase::Data,
            ReadPhase::Data if count == 0 => {
                if read.filled != self.sector.len() {
                    return Err(Error::BadLength);
                }
                return Ok(Poll::Ready(()));
            }
            ReadPhase::Data => {
                if count > self.sector.len() - read.filled || count % 4 != 0 {
                    return Err(Error::BadLength);
                }
                read.filled += count;
            }
        }
        read.polls = self.card.polls;
        Ok(Poll::Pending)
    }
}

impl<H: Host> BlockDevice for StreamingCard<H> {
    type Error = StreamingError;

    fn cache_id(&self) -> Option<[u32; 4]> {
        self.card.cache_id()
    }

    fn cache_writable(&self) -> bool {
        !self.streaming.get() && self.card.cache_writable()
    }
    fn cache_write(&mut self, lba: u64, data: &[u8; 512]) -> bool {
        !self.streaming.get() && self.card.cache_write(lba, data)
    }

    fn sectors(&self) -> u64 {
        self.card.sectors()
    }

    fn check_media(&mut self) -> Result<(), Self::Error> {
        self.card.check_media().map_err(StreamingError::Sd)
    }

    fn read_sector(&mut self, lba: u64, out: &mut [u8; 512]) -> Result<(), Self::Error> {
        if !self.streaming.get() {
            return self.card.read_sector(lba, out).map_err(StreamingError::Sd);
        }
        if self.card.sectors == 0 {
            return Err(StreamingError::Sd(Error::Invalidated));
        }
        if lba >= self.card.sectors {
            return Err(StreamingError::Sd(Error::OutOfRange));
        }
        let lba = u32::try_from(lba).map_err(|_| StreamingError::Sd(Error::OutOfRange))?;
        let read = self.read.take().unwrap_or(SectorRead {
            lba,
            phase: ReadPhase::Idle,
            polls: self.card.polls,
            filled: 0,
        });
        if read.lba != lba {
            // A different request cannot claim the existing FIFO.
            self.card.invalidate();
            return Err(StreamingError::Sd(Error::Invalidated));
        }
        self.poll_sector(read)?;
        *out = self.sector;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Command::*;
    use Response::*;

    const LIMITS: Limits = Limits {
        polls: 3,
        attempts: 2,
    };
    const READY: u32 = 0xc0ff_8000;
    const RCA: u16 = 0xabcd;
    const CSD: [u32; 4] = [0x1234, 0x2345_7654, 0x5b59_0001, 0x400e_0032];
    const COUNT: u64 = 0x12346 * 1024;

    struct Mock {
        script: [(Command, Response); 10],
        started: usize,
        reads: usize,
        last_lba: u32,
        status: u32,
        response_error: Option<u32>,
        busy: u32,
        pending: u32,
        words: usize,
        length: usize,
        stall: Option<usize>,
        fault: Option<usize>,
        removed: bool,
        remove_on_response: Option<usize>,
        remove_on_data: Option<usize>,
        aborts: usize,
    }

    impl Default for Mock {
        fn default() -> Self {
            Self {
                script: [
                    (Idle, NoResponse),
                    (InterfaceCondition, Short(0x1aa)),
                    (App, Short(0x20)),
                    (OperatingCondition, Short(0x00ff_8000)),
                    (App, Short(0x20)),
                    (OperatingCondition, Short(READY)),
                    (AllSendCid, Long([1, 2, 3, 4])),
                    (SendRca, Short(0xabcd_0500)),
                    (SendCsd(RCA), Long(CSD)),
                    (Select(RCA), Short(0x700)),
                ],
                started: 0,
                reads: 0,
                last_lba: 0,
                status: 0x900,
                response_error: None,
                busy: 0,
                pending: 0,
                words: 0,
                length: 128,
                stall: None,
                fault: None,
                removed: false,
                remove_on_response: None,
                remove_on_data: None,
                aborts: 0,
            }
        }
    }

    impl Host for Mock {
        fn present(&mut self) -> bool {
            !self.removed
        }

        fn poll_idle(&mut self) -> Result<Poll<()>, Error> {
            if self.busy > 0 {
                self.busy -= 1;
                return Ok(Poll::Pending);
            }
            Ok(Poll::Ready(()))
        }

        fn start(&mut self, cmd: Command) -> Result<(), Error> {
            assert!(!self.removed);
            assert_eq!(self.busy, 0);
            if self.started < self.script.len() {
                assert_eq!(cmd, self.script[self.started].0);
            } else if self.started == self.script.len() {
                assert_eq!(cmd, Status(RCA));
            } else {
                let Read(lba) = cmd else {
                    panic!("unexpected {cmd:?}")
                };
                self.last_lba = lba;
                self.reads += 1;
                self.words = 0;
            }
            self.started += 1;
            Ok(())
        }

        fn poll_response(&mut self) -> Result<Poll<Response>, Error> {
            if let Some(flags) = self.response_error {
                return Err(Error::Controller(flags));
            }
            if self.pending > 0 {
                self.pending -= 1;
                return Ok(Poll::Pending);
            }
            if self.remove_on_response == Some(self.started) {
                self.removed = true;
            }
            if self.started == self.script.len() {
                self.busy = 2;
            }
            Ok(Poll::Ready(
                self.script
                    .get(self.started - 1)
                    .map_or(Short(self.status), |pair| pair.1),
            ))
        }

        fn poll_data(&mut self) -> Result<Poll<Data>, Error> {
            assert_ne!(self.reads, 0);
            if self.stall == Some(self.words) {
                return Ok(Poll::Pending);
            }
            if self.fault == Some(self.words) {
                return Err(Error::Controller(1 << 7));
            }
            if self.remove_on_data == Some(self.words) {
                self.removed = true;
            }
            if self.words == self.length {
                return Ok(Poll::Ready(Data::Complete));
            }
            let word = 0x0302_0100 + ((self.words as u32 % 64) * 0x0404_0404);
            self.words += 1;
            Ok(Poll::Ready(Data::Word(word)))
        }

        fn abort(&mut self) {
            self.aborts += 1;
        }
    }

    #[test]
    fn modeled_controller_requests() {
        for (cmd, word, arg) in [
            (Idle, 0x8100, 0),
            (InterfaceCondition, 0x2148, 0x1aa),
            (App, 0x2177, 0),
            (OperatingCondition, 0x2069, 0x40ff_8000),
            (AllSendCid, 0x21c2, 0),
            (SendRca, 0x2143, 0),
            (SendCsd(RCA), 0x21c9, 0xabcd_0000),
            (Select(RCA), 0x2147, 0xabcd_0000),
            (Status(RCA), 0x214d, 0xabcd_0000),
            (Read(123), 0x2351, 123),
        ] {
            assert_eq!(cmd.word(), 0xa000_0000 | word);
            assert_eq!(cmd.argument(), arg);
            assert_eq!(cmd.read_bytes(), (word == 0x2351).then_some(512));
        }
    }

    #[test]
    fn reads_sector_addresses_and_fifo_bytes() {
        let mut host = Mock {
            busy: 2,
            pending: 2,
            ..Mock::default()
        };
        let mut card = Card::init(&mut host, LIMITS).unwrap();
        assert_eq!(card.sectors(), COUNT);
        let mut out = [0xaa; 512];
        for lba in [COUNT, 1 << 32, u64::MAX] {
            assert_eq!(card.read_sector(lba, &mut out), Err(Error::OutOfRange));
        }
        assert_eq!(out, [0xaa; 512]);
        assert_eq!(card.host.reads, 0);
        for lba in [0, 1, COUNT - 1] {
            card.read_sector(lba, &mut out).unwrap();
            assert_eq!(u64::from(card.host.last_lba), lba);
            for (i, byte) in out.iter().enumerate() {
                assert_eq!(*byte, i as u8);
            }
        }
        assert_eq!(card.host.reads, 3);
        assert_eq!(card.host.aborts, 0);
    }

    #[test]
    fn capacity_uses_all_22_bits_without_wrapping_the_count() {
        let mut host = Mock::default();
        host.script[8].1 = Long([0, 0xffff_0000, 0x0009_003f, 0x4000_0000]);
        let mut card = Card::init(&mut host, LIMITS).unwrap();
        assert_eq!(card.sectors(), 1 << 32);
        card.read_sector((1 << 32) - 1, &mut [0; 512]).unwrap();
        assert_eq!(card.host.last_lba, u32::MAX);
        assert_eq!(
            card.read_sector(1 << 32, &mut [0; 512]),
            Err(Error::OutOfRange)
        );
        assert_eq!(
            capacity([0, 0x3fff_0000, 0x0009_0000, 0x4000_0000]),
            Ok(1 << 24)
        );
    }

    #[test]
    fn identification_stops_at_invalid_reply() {
        for (index, reply, error) in [
            (0, Short(0), Error::BadResponse(Idle)),
            (1, Short(0x2aa), Error::BadResponse(InterfaceCondition)),
            (1, Short(0x1ab), Error::BadResponse(InterfaceCondition)),
            (2, Short(0), Error::BadResponse(App)),
            (2, Short(0x0040_0020), Error::CardStatus(0x0040_0020)),
            (5, Short(0x80ff_8000), Error::UnsupportedCard),
            (5, Short(0xc000_0000), Error::UnsupportedCard),
            (5, Short(0xc1ff_8000), Error::UnsupportedCard),
            (5, Short(0), Error::Timeout(Phase::PowerUp)),
            (6, Long([0; 4]), Error::BadResponse(AllSendCid)),
            (7, Short(0), Error::BadResponse(SendRca)),
            (7, Short(0xabcd_2000), Error::BadResponse(SendRca)),
            (8, Short(0), Error::BadResponse(SendCsd(RCA))),
            (8, Long([0, 0, 0x90000, 0]), Error::InvalidCsd),
            (8, Long([0, 0, 0x90001, 0x8000_0000]), Error::InvalidCsd),
            (8, Long([0, 0, 0x80001, 0x4000_0000]), Error::InvalidCsd),
            (
                8,
                Long([0, 0x0fff_0000, 0x90000, 0x4000_0000]),
                Error::InvalidCsd,
            ),
            (9, Short(1 << 25), Error::CardStatus(1 << 25)),
        ] {
            let mut host = Mock::default();
            host.script[index].1 = reply;
            assert_eq!(Card::init(&mut host, LIMITS).err(), Some(error));
            assert_eq!(host.started, index + 1);
            assert_eq!(host.aborts, 1);
        }
    }

    #[test]
    fn selection_requires_ready_transfer_state() {
        for status in [0x700, 0x800] {
            let mut host = Mock {
                status,
                ..Mock::default()
            };
            assert_eq!(
                Card::init(&mut host, LIMITS).err(),
                Some(Error::CardStatus(status))
            );
        }
    }

    #[test]
    fn init_waits_are_bounded_and_removal_wins_over_completion() {
        for (mut host, phase, commands) in [
            (
                Mock {
                    busy: 3,
                    ..Mock::default()
                },
                Phase::Idle,
                0,
            ),
            (
                Mock {
                    pending: 3,
                    ..Mock::default()
                },
                Phase::Response,
                1,
            ),
        ] {
            assert_eq!(
                Card::init(&mut host, LIMITS).err(),
                Some(Error::Timeout(phase))
            );
            assert_eq!(host.started, commands);
            assert_eq!(host.aborts, 1);
        }
        for n in 0..=11 {
            let mut host = Mock {
                removed: n == 0,
                remove_on_response: Some(n),
                ..Mock::default()
            };
            assert_eq!(Card::init(&mut host, LIMITS).err(), Some(Error::Removed));
            assert_eq!(host.started, n);
            assert_eq!(host.aborts, 1);
        }
    }

    #[test]
    fn zero_budgets_and_single_power_up_attempt() {
        for (polls, attempts, phase, started) in [
            (0, 2, Phase::Idle, 0),
            (3, 0, Phase::PowerUp, 2),
            (3, 1, Phase::PowerUp, 4),
            (2, 2, Phase::Idle, 10), // CMD7 is still busy
        ] {
            let mut host = Mock::default();
            let limits = Limits { polls, attempts };
            assert_eq!(
                Card::init(&mut host, limits).err(),
                Some(Error::Timeout(phase))
            );
            assert_eq!(host.started, started);
            assert_eq!(host.aborts, 1);
        }
    }

    fn failed_read(setup: impl FnOnce(&mut Mock), error: Error) {
        let mut host = Mock::default();
        let mut card = Card::init(&mut host, LIMITS).unwrap();
        setup(card.host);
        let mut out = [0x5a; 512];
        assert_eq!(card.read_sector(17, &mut out), Err(error));
        assert_eq!(out, [0x5a; 512]);
        assert_eq!(card.sectors(), 0);
        let requests = card.host.started;
        card.host.removed = false;
        assert_eq!(card.read_sector(0, &mut out), Err(Error::Invalidated));
        assert_eq!(card.host.started, requests);
        assert_eq!(card.host.aborts, 1);
    }

    #[test]
    fn media_check_latches_removal_without_issuing_a_command() {
        let mut host = Mock::default();
        let mut card = Card::init(&mut host, LIMITS).unwrap();
        let commands = card.host.started;
        assert_eq!(card.check_media(), Ok(()));
        card.host.removed = true;
        assert_eq!(card.check_media(), Err(Error::Removed));
        assert_eq!(card.sectors(), 0);
        card.host.removed = false;
        assert_eq!(card.check_media(), Err(Error::Invalidated));
        assert_eq!(card.host.started, commands);
        assert_eq!(card.host.aborts, 1);
    }

    #[test]
    fn incomplete_or_failed_transfers_never_publish_partial_data() {
        for n in [0, 67, 128] {
            failed_read(|h| h.stall = Some(n), Error::Timeout(Phase::Data));
            failed_read(|h| h.fault = Some(n), Error::Controller(0x80));
            failed_read(|h| h.remove_on_data = Some(n), Error::Removed);
        }
        for n in [0, 127, 129] {
            failed_read(|h| h.length = n, Error::BadLength);
        }
        failed_read(|h| h.status = 1 << 31, Error::CardStatus(1 << 31));
        failed_read(|h| h.response_error = Some(0x40), Error::Controller(0x40));
        failed_read(|h| h.remove_on_response = Some(12), Error::Removed);
        failed_read(|h| h.removed = true, Error::Removed);
        failed_read(|h| h.busy = 3, Error::Timeout(Phase::Idle));
        failed_read(|h| h.pending = 3, Error::Timeout(Phase::Response));
    }

    #[test]
    fn streaming_read_publishes_only_after_final_completion() {
        let mut host = Mock::default();
        let mut card = StreamingCard::new(Card::init(&mut host, LIMITS).unwrap());
        card.enable_streaming();
        let mut out = [0x5a; 512];
        // Issue CMD17, consume its response, then collect the 128 words.
        for _ in 0..130 {
            assert_eq!(card.read_sector(17, &mut out), Err(StreamingError::Pending));
            assert_eq!(out, [0x5a; 512]);
        }
        assert_eq!(card.read_sector(17, &mut out), Ok(()));
        for (i, byte) in out.iter().enumerate() {
            assert_eq!(*byte, i as u8);
        }
        let host = card.shutdown();
        assert_eq!(host.reads, 1);
        assert_eq!(host.aborts, 1);
    }

    #[test]
    fn streaming_read_discards_partial_data_on_fault_or_timeout() {
        for error in [
            Error::Controller(0x80),
            Error::Timeout(Phase::Data),
            Error::Removed,
        ] {
            let mut host = Mock::default();
            let card = Card::init(&mut host, LIMITS).unwrap();
            match error {
                Error::Controller(_) => card.host.fault = Some(67),
                Error::Timeout(_) => card.host.stall = Some(67),
                Error::Removed => card.host.remove_on_data = Some(67),
                _ => unreachable!(),
            }
            let mut card = StreamingCard::new(card);
            card.enable_streaming();
            let mut out = [0x5a; 512];
            let result = (0..140)
                .map(|_| card.read_sector(17, &mut out))
                .find(|result| *result != Err(StreamingError::Pending));
            assert_eq!(result, Some(Err(StreamingError::Sd(error))));
            assert_eq!(out, [0x5a; 512]);
            assert_eq!(
                card.read_sector(17, &mut out),
                Err(StreamingError::Sd(Error::Invalidated))
            );
            let host = card.shutdown();
            assert_eq!(host.reads, 1);
            assert_eq!(host.aborts, 1);
        }
    }
}
