//! Sparse internal media and polled SDMMC1 PIO for the Nano player.

use std::collections::BTreeMap;

pub(super) const BASE: u32 = 0x6003_0000;
const CTRL: u32 = 0x00;
const PWREN: u32 = 0x04;
const CLKENA: u32 = 0x10;
const BLKSIZ: u32 = 0x1c;
const BYTCNT: u32 = 0x20;
const CMDARG: u32 = 0x28;
const CMD: u32 = 0x2c;
const RESP0: u32 = 0x30;
const RINTSTS: u32 = 0x44;
pub(super) const STATUS: u32 = 0x48;
const FIFO: u32 = 0x200;

const START: u32 = 1 << 31;
const CLOCK_UPDATE: u32 = 1 << 21;
const DATA: u32 = 1 << 9;
const WRITE: u32 = 1 << 10;
const DONE: u32 = 1 << 2;
const TRANSFER: u32 = 1 << 3;
const TIMEOUT: u32 = 1 << 8;
const DATA_ERROR: u32 = 1 << 7;
const DATA_TIMEOUT: u32 = 1 << 9;
const FIFO_ERROR: u32 = 1 << 11;
const EMPTY: u32 = 1 << 2;
const FULL: u32 = 1 << 3;
const BUSY: u32 = 1 << 9;

const SECTOR_BYTES: usize = 512;
const PRIMARY_SLOT_LBA: u32 = 8192;
const SIGNAL_STORE_LBA: u32 =
    PRIMARY_SLOT_LBA + (opendac::signal_store::OFFSET / SECTOR_BYTES) as u32;
const PLAYBACK_STORE_LBA: u32 =
    PRIMARY_SLOT_LBA + (opendac::playback_store::OFFSET / SECTOR_BYTES) as u32;
const _: () = {
    use opendac::{playback_store, signal_store};
    assert!(signal_store::OFFSET.is_multiple_of(SECTOR_BYTES));
    assert!(signal_store::BYTES.is_multiple_of(SECTOR_BYTES));
    assert!(playback_store::OFFSET == signal_store::OFFSET + signal_store::BYTES);
    assert!(playback_store::BYTES.is_multiple_of(SECTOR_BYTES));
};
type Sector = [u8; SECTOR_BYTES];
const RCA: u32 = 1 << 16;
const SD_RCA: u32 = 0x1234 << 16;
const SENDING: u32 = 5 << 9;
const RECEIVING: u32 = 6 << 9;
const PROGRAMMING: u32 = 7 << 9;
const STOP: u32 = 1 << 14;
const STOP_MODE: u32 = 63 | DATA | WRITE | (3 << 13);
const READY_TRAN: u32 = 0x900;
const USER_START: u32 = 471_104;
const SECTORS: u32 = 983_040;
const PARTITION_LEN: u32 = SECTORS - USER_START;
const RESERVED: u32 = 320;
const FAT_SECTORS: u32 = 3936;

// CSD v1 with 512-byte blocks, C_SIZE_MULT=6 and 25 MHz TRAN_SPEED.
const SD_C_SIZE: u32 = SECTORS / 256 - 1;
const SD_CSD: [u32; 4] = [
    0,
    ((SD_C_SIZE & 3) << 30) | (6 << 15),
    (9 << 16) | (SD_C_SIZE >> 2),
    0x32,
];

#[derive(Default)]
struct SdFaults {
    stop_timeout: bool,
    stuck_busy: bool,
    data: Option<DataFault>,
}

struct DataFault {
    command: u32,
    lba: u32,
    after_words: u32,
    interrupt: u32,
}

#[derive(Default, PartialEq, Eq)]
enum Busy {
    #[default]
    Clear,
    Polls(u8),
    Stuck,
}

/// Host-owned SDMMC1 media. Untouched sectors occupy no storage and read as zero.
pub struct EmmcImage {
    retail: bool,
    sectors: BTreeMap<u32, Sector>,
    byte_addressed_sd: bool,
    sd_faults: SdFaults,
}

/// Seed for the sectors supplied by a player image on a fresh card.
pub(super) struct SignalBacking {
    header: Sector,
    bytes: Box<[u8]>,
    playback: Option<Box<[u8]>>,
}

impl SignalBacking {
    pub(super) fn new(store: super::image::SignalStore<'_>) -> Self {
        Self {
            header: *store.header,
            bytes: Box::from(&store.bytes[..]),
            playback: store.playback.map(|bytes| Box::from(&bytes[..])),
        }
    }

    #[cfg(test)]
    pub(super) fn staged_word(&self, address: u32) -> Option<u32> {
        use opendac::playback_store::{BASE, CACHE, EXTENT, RUN};
        let offset = address.checked_sub(BASE + RUN as u32)? as usize;
        if offset >= CACHE * 2 {
            return None;
        }
        let part = &self.playback.as_ref()?[offset / CACHE * EXTENT..];
        let len = u32::from_le_bytes(part[12..16].try_into().unwrap()) as usize;
        let pos = offset % CACHE;
        (pos < len.next_multiple_of(SECTOR_BYTES))
            .then(|| u32::from_le_bytes(part[pos..pos + 4].try_into().unwrap()))
    }

    pub(super) fn populate(&self, image: &mut EmmcImage) {
        let playback = self.playback.as_deref().unwrap_or_default();
        let end = PLAYBACK_STORE_LBA + (playback.len() / SECTOR_BYTES) as u32;
        if image.retail
            || image.sectors.contains_key(&PRIMARY_SLOT_LBA)
            || image.sectors.range(SIGNAL_STORE_LBA..end).next().is_some()
        {
            return;
        }
        image.store(PRIMARY_SLOT_LBA, self.header);
        let sectors = self
            .bytes
            .chunks_exact(SECTOR_BYTES)
            .chain(playback.chunks_exact(SECTOR_BYTES));
        for (lba, sector) in (SIGNAL_STORE_LBA..end).zip(sectors) {
            image.store(lba, sector.try_into().unwrap());
        }
    }
}

impl EmmcImage {
    /// Build a fresh, disposable physical SD layout. See docs/development/internal-storage.md.
    /// Loader LBA zero begins 8192 sectors into the device, after the boot metadata.
    pub(super) fn retail(data: &[u8]) -> Self {
        const MBR: u32 = USER_START - 64;
        let mut media = Self::formatted_internal_sd();
        media.retail = true;
        let mut header = [0; SECTOR_BYTES];
        put32(&mut header, 0, 0xfcdc_8c3b);
        media.store(64, header);
        let mut geometry = [0; SECTOR_BYTES];
        geometry[2..4].copy_from_slice(&(((MBR - PRIMARY_SLOT_LBA) / 2048) as u16).to_le_bytes());
        geometry[10..14].copy_from_slice(b"NANO");
        media.store(65, geometry);
        for (i, chunk) in data.chunks(SECTOR_BYTES).enumerate() {
            let mut sector = [0; SECTOR_BYTES];
            sector[..chunk.len()].copy_from_slice(chunk);
            media.store(PRIMARY_SLOT_LBA + i as u32, sector);
        }
        media
    }

    /// Create an empty FAT32 volume with the unshifted Nano eMMC geometry.
    pub fn formatted() -> Self {
        let mut image = Self {
            retail: false,
            sectors: BTreeMap::new(),
            byte_addressed_sd: false,
            sd_faults: SdFaults::default(),
        };

        let mut mbr = [0; SECTOR_BYTES];
        mbr[450] = 0x0c;
        put32(&mut mbr, 454, 64);
        put32(&mut mbr, 458, PARTITION_LEN);
        mbr[510..].copy_from_slice(&[0x55, 0xaa]);
        image.store(USER_START - 64, mbr);

        let mut boot = [0; SECTOR_BYTES];
        boot[..3].copy_from_slice(&[0xeb, 0x58, 0x90]);
        boot[3..11].copy_from_slice(b"MSWIN4.1");
        boot[11..17].copy_from_slice(&[0, 2, 1, 64, 1, 2]);
        boot[21] = 0xf8;
        put32(&mut boot, 28, 64);
        put32(&mut boot, 32, PARTITION_LEN);
        put32(&mut boot, 36, FAT_SECTORS);
        put32(&mut boot, 44, 2);
        boot[48..52].copy_from_slice(&[1, 0, 6, 0]);
        boot[64] = 0x80;
        boot[66] = 0x29;
        boot[71..82].copy_from_slice(b"NO NAME    ");
        boot[82..90].copy_from_slice(b"FAT32   ");
        boot[510..].copy_from_slice(&[0x55, 0xaa]);
        image.store(USER_START, boot);
        image.store(USER_START + 6, boot);

        let mut info = [0; SECTOR_BYTES];
        put32(&mut info, 0, 0x4161_5252);
        put32(&mut info, 484, 0x6141_7272);
        put32(
            &mut info,
            488,
            PARTITION_LEN - RESERVED - 2 * FAT_SECTORS - 1,
        );
        put32(&mut info, 492, 3);
        put32(&mut info, 508, 0xaa55_0000);
        image.store(USER_START + 1, info);
        image.store(USER_START + 7, info);

        let mut fat = [0; SECTOR_BYTES];
        put32(&mut fat, 0, 0x0fff_fff8);
        put32(&mut fat, 4, 0x0fff_ffff);
        put32(&mut fat, 8, 0x0fff_ffff); // Empty root directory, cluster 2.
        image.store(USER_START + RESERVED, fat);
        image.store(USER_START + RESERVED + FAT_SECTORS, fat);
        image
    }

    /// Create the same FAT32 geometry on an opt-in byte-addressed internal SD card.
    pub fn formatted_internal_sd() -> Self {
        Self {
            byte_addressed_sd: true,
            ..Self::formatted()
        }
    }

    /// Time out the next valid SD CMD12. A later stop can still finish the transfer.
    pub fn with_stop_timeout(mut self) -> Self {
        self.sd_faults.stop_timeout = true;
        self
    }

    /// Hold the next SD post-write or post-stop busy period until reset.
    pub fn with_stuck_busy(mut self) -> Self {
        self.sd_faults.stuck_busy = true;
        self
    }

    /// Raise a data CRC interrupt after this many FIFO words of the matching SD command.
    pub fn with_data_crc_error(self, command: u32, lba: u32, after_words: u32) -> Self {
        self.with_data_fault(command, lba, after_words, DATA_ERROR)
    }

    /// Raise a data timeout after this many FIFO words of the matching SD command.
    pub fn with_data_timeout(self, command: u32, lba: u32, after_words: u32) -> Self {
        self.with_data_fault(command, lba, after_words, DATA_TIMEOUT)
    }

    /// Signal data completion early after this many FIFO words of the matching SD command.
    pub fn with_short_transfer(self, command: u32, lba: u32, after_words: u32) -> Self {
        self.with_data_fault(command, lba, after_words, TRANSFER)
    }

    fn with_data_fault(mut self, command: u32, lba: u32, after_words: u32, interrupt: u32) -> Self {
        self.sd_faults.data = Some(DataFault {
            command,
            lba,
            after_words,
            interrupt,
        });
        self
    }

    /// Inspect a physical sector. Returns `None` beyond the advertised capacity.
    pub fn read_sector(&self, lba: u32) -> Option<[u8; 512]> {
        (lba < SECTORS).then(|| self.sectors.get(&lba).copied().unwrap_or([0; SECTOR_BYTES]))
    }

    pub(super) fn store(&mut self, lba: u32, bytes: Sector) {
        if bytes == [0; SECTOR_BYTES] {
            self.sectors.remove(&lba);
        } else {
            self.sectors.insert(lba, bytes);
        }
    }
}

fn put32(sector: &mut Sector, offset: usize, value: u32) {
    sector[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

#[derive(Default, PartialEq, Eq)]
enum Card {
    #[default]
    Idle,
    Ready,
    Identification,
    Standby,
    Transfer,
}

enum Transfer {
    None,
    Read,
    Write(u32),
}

pub(super) struct Controller {
    pub(super) image: EmmcImage,
    card: Card,
    app_cmd: bool,
    long_csd: bool,
    busy: Busy,
    sd_faults: SdFaults,
    data_fault: Option<DataFault>,
    stop_state: u32,
    power: bool,
    clock: bool,
    divider: u32,
    next_sector: u32,
    block_size: u32,
    byte_count: u32,
    argument: u32,
    command: u32,
    response: u32,
    irq_control: u32,
    irq_mask: u32,
    prefill: Vec<u32>,
    interrupts: u32,
    transfer: Transfer,
    offset: usize,
    remaining: u32,
    stop_pending: bool,
    sector: Sector,
}

impl Controller {
    pub(super) fn new(mut image: EmmcImage) -> Self {
        Self {
            sd_faults: std::mem::take(&mut image.sd_faults),
            image,
            card: Card::Idle,
            app_cmd: false,
            long_csd: false,
            busy: Busy::Clear,
            data_fault: None,
            stop_state: 0,
            power: false,
            clock: false,
            divider: 0,
            next_sector: 0,
            block_size: 0,
            byte_count: 0,
            argument: 0,
            command: 0,
            response: 0,
            irq_control: 0,
            irq_mask: 0,
            prefill: Vec::new(),
            interrupts: 0,
            transfer: Transfer::None,
            offset: 0,
            remaining: 0,
            stop_pending: false,
            sector: [0; SECTOR_BYTES],
        }
    }

    pub(super) fn reset(&mut self) {
        self.card = Card::Idle;
        self.app_cmd = false;
        self.long_csd = false;
        self.busy = Busy::Clear;
        self.data_fault = None;
        self.stop_state = 0;
        self.stop_pending = false;
        self.command = 0;
        self.response = 0;
        self.irq_control = 0;
        self.irq_mask = 0;
        self.prefill.clear();
        self.interrupts = 0;
        self.transfer = Transfer::None;
    }

    // The guest IRQ handler services the FIFO in bursts until transfer complete.
    fn raw_irq(&self) -> u32 {
        self.interrupts
            | if self.irq_control & 16 != 0 {
                match self.transfer {
                    Transfer::Read => 32,
                    Transfer::Write(_) => 16,
                    _ => 0,
                }
            } else {
                0
            }
    }
    pub(super) fn irq(&self) -> bool {
        self.image.retail && self.irq_control & 16 != 0 && self.raw_irq() & self.irq_mask != 0
    }
    pub(super) fn read(&mut self, offset: u32) -> u32 {
        match offset {
            CTRL => self.irq_control,
            0x24 => self.irq_mask,
            0x40 => self.raw_irq() & self.irq_mask,
            8 => self.divider,
            CMD => self.command,
            RESP0 => self.response,
            0x34 | 0x38 | 0x3c if self.long_csd => SD_CSD[((offset - RESP0) / 4) as usize],
            RINTSTS => self.raw_irq(),
            STATUS => match self.transfer {
                Transfer::Read => {
                    let mut words = ((SECTOR_BYTES - self.offset) / 4).min(32) as u32;
                    if let Some(fault) = &self.data_fault {
                        words = words.min(fault.after_words);
                    }
                    BUSY | (words << 17) | if words == 32 { FULL } else { 0 }
                }
                Transfer::Write(_) => BUSY | EMPTY,
                Transfer::None if self.stop_pending && !self.image.retail => BUSY | EMPTY,
                Transfer::None => {
                    if let Busy::Polls(remaining) = self.busy {
                        self.busy = if remaining == 1 {
                            Busy::Clear
                        } else {
                            Busy::Polls(remaining - 1)
                        };
                        BUSY | EMPTY
                    } else if self.busy == Busy::Stuck {
                        BUSY | EMPTY
                    } else {
                        EMPTY
                    }
                }
            },
            FIFO => self.read_fifo(),
            _ => 0,
        }
    }

    pub(super) fn write(&mut self, offset: u32, value: u32) {
        match offset {
            CTRL if value & 7 != 0 => self.reset(),
            CTRL if self.image.retail => self.irq_control = value,
            0x24 if self.image.retail => self.irq_mask = value,
            PWREN => {
                self.power = value & 1 != 0;
                if !self.power {
                    self.reset();
                }
            }
            8 => self.divider = value,
            CLKENA => self.clock = value & 1 != 0,
            BLKSIZ => self.block_size = value,
            BYTCNT => self.byte_count = value,
            CMDARG => self.argument = value,
            CMD if value & START != 0 => self.execute(value),
            RINTSTS => self.interrupts &= !value,
            FIFO => self.write_fifo(value),
            _ => {}
        }
    }

    fn execute(&mut self, value: u32) {
        self.command = value & !START;
        if value & CLOCK_UPDATE != 0 {
            return;
        }
        self.response = 0;
        self.long_csd = false;
        let sd = self.image.byte_addressed_sd;
        if sd && self.power && self.clock && self.sd_transfer_command(value) {
            return;
        }
        if !matches!(self.transfer, Transfer::None) {
            self.interrupts |= DATA_ERROR;
            return;
        }
        if !self.power || !self.clock {
            self.interrupts |= TIMEOUT | if self.irq_control & 16 != 0 { DONE } else { 0 };
            return;
        }
        let mode = value & (DATA | WRITE);
        if self.stop_pending {
            if value & STOP_MODE == 12 | STOP && self.argument == 0 {
                self.stop_pending = false;
                self.interrupts |= DONE;
                self.response = READY_TRAN;
            } else {
                self.interrupts |= DATA_ERROR;
            }
            return;
        }
        let app_cmd = std::mem::take(&mut self.app_cmd);
        let rca = if sd { SD_RCA } else { RCA };
        match (value & 63, mode, &self.card) {
            (0, 0, _) => self.card = Card::Idle,
            (1, 0, Card::Idle | Card::Ready) if !sd => {
                self.card = Card::Ready;
                self.response = 0xc0ff_8000; // Ready, sector addressing, supported voltage.
            }
            (8, 0, Card::Idle) if sd && self.argument == 0x1aa => self.response = self.argument,
            (55, 0, Card::Idle | Card::Ready) if sd && self.argument == 0 => {
                self.app_cmd = true;
                self.response = 1 << 5;
            }
            (41, 0, Card::Idle | Card::Ready)
                if sd && app_cmd && self.argument & 0x00ff_8000 != 0 =>
            {
                self.card = Card::Ready;
                self.response = 0x80ff_8000;
            }
            (2, 0, Card::Ready) => self.card = Card::Identification,
            (3, 0, Card::Identification) if !sd && self.argument == rca => {
                self.card = Card::Standby
            }
            (3, 0, Card::Identification) if sd && self.argument == 0 => {
                self.card = Card::Standby;
                self.response = rca | (3 << 9);
            }
            (9, 0, Card::Standby) if self.argument == rca => {
                self.long_csd = sd;
                if sd {
                    self.response = SD_CSD[0];
                }
            }
            (7, 0, Card::Standby) if self.argument == rca => {
                self.card = Card::Transfer;
                self.response = READY_TRAN;
            }
            (55, 0, Card::Transfer) if sd && self.argument == rca => {
                self.app_cmd = true;
                self.response = READY_TRAN | 32;
            }
            // ACMD51 returns the eight-byte SD configuration register.
            (51, DATA, Card::Transfer) if self.image.retail && app_cmd && self.byte_count == 8 => {
                self.sector.fill(0);
                self.offset = 504;
                self.sector[504..506].copy_from_slice(&[2, 5]);
                self.remaining = 1;
                self.transfer = Transfer::Read;
                self.response = READY_TRAN;
            }
            (42, 0, Card::Transfer) if self.image.retail && app_cmd => self.response = READY_TRAN,
            (6, 0, Card::Transfer) if sd && app_cmd && matches!(self.argument, 0 | 2) => {
                self.response = READY_TRAN
            }
            (13, 0, Card::Transfer) if self.argument == rca => self.response = READY_TRAN,
            (16, 0, Card::Transfer) if sd && self.argument == SECTOR_BYTES as u32 => {
                self.response = READY_TRAN;
            }
            (index @ (8 | 17 | 18 | 24 | 25), _, Card::Transfer)
                if mode & DATA != 0 && (!sd || index != 8) =>
            {
                let lba = if sd {
                    if !self.argument.is_multiple_of(SECTOR_BYTES as u32) {
                        self.interrupts |= DATA_ERROR;
                        return;
                    }
                    self.argument / SECTOR_BYTES as u32
                } else {
                    self.argument
                };
                let multi = matches!(index, 18 | 25);
                let count = self.byte_count / 512;
                let expected = if matches!(index, 24 | 25) {
                    DATA | WRITE
                } else {
                    DATA
                };
                // Guest overlay loads use larger CMD18 reads below the user partition.
                let large_transfer = self.image.retail && (index == 18 || lba >= USER_START - 64);
                let max_blocks = if large_transfer { 512 } else { 8 };
                if mode != expected
                    || self.block_size != SECTOR_BYTES as u32
                    || !self.byte_count.is_multiple_of(512)
                    || if multi {
                        !(2..=max_blocks).contains(&count) || (lba < USER_START && !large_transfer)
                    } else {
                        count != 1
                    }
                    || lba.checked_add(count).is_none_or(|end| end > SECTORS)
                    || (index == 8 && self.argument != 0)
                {
                    self.interrupts |= DATA_ERROR;
                    return;
                }
                self.offset = 0;
                self.remaining = count;
                self.next_sector = lba;
                self.stop_pending = multi;
                self.stop_state = if expected == DATA { SENDING } else { RECEIVING };
                self.response = READY_TRAN;
                self.transfer = match index {
                    8 => {
                        // EXT_CSD reports the user partition with 512-byte sectors
                        // and the write cache disabled.
                        self.sector = [0; SECTOR_BYTES];
                        put32(&mut self.sector, 212, SECTORS);
                        Transfer::Read
                    }
                    17 | 18 => {
                        self.sector = self.image.read_sector(lba).unwrap();
                        Transfer::Read
                    }
                    _ => Transfer::Write(lba),
                };
                if expected & WRITE != 0 {
                    for word in std::mem::take(&mut self.prefill) {
                        self.write_fifo(word);
                    }
                }
                if sd
                    && self.sd_faults.data.as_ref().is_some_and(|fault| {
                        fault.command == index
                            && fault.lba == lba
                            && fault.after_words < self.byte_count / 4
                    })
                {
                    self.data_fault = self.sd_faults.data.take();
                    self.check_data_fault(0);
                }
            }
            _ => {
                // Unsupported commands, including SD probes on MMC, time out.
                self.interrupts |= TIMEOUT | if self.irq_control & 16 != 0 { DONE } else { 0 };
                return;
            }
        }
        self.interrupts |= DONE;
    }

    fn sd_transfer_command(&mut self, value: u32) -> bool {
        let mode = value & STOP_MODE;
        if self.stop_pending
            && (mode == 12 | STOP || self.image.retail && mode == 12 | STOP | (1 << 13))
            && (self.argument == 0 || self.image.retail && self.argument == SD_RCA)
        {
            if std::mem::take(&mut self.sd_faults.stop_timeout) {
                self.interrupts |= TIMEOUT | if self.irq_control & 16 != 0 { DONE } else { 0 };
                return true;
            }
            self.stop_pending = false;
            self.transfer = Transfer::None;
            self.data_fault = None;
            self.response = READY_TRAN;
            self.interrupts |= DONE;
            self.begin_busy();
        } else if (self.stop_pending || self.busy != Busy::Clear)
            && value & (63 | DATA | WRITE) == 13
            && self.argument == SD_RCA
        {
            self.response = if self.stop_pending {
                self.stop_state
            } else {
                PROGRAMMING
            };
            self.interrupts |= DONE;
        } else if self.busy != Busy::Clear {
            self.interrupts |= DATA_ERROR;
        } else {
            return false;
        }
        true
    }

    fn begin_busy(&mut self) {
        self.busy = if std::mem::take(&mut self.sd_faults.stuck_busy) {
            Busy::Stuck
        } else {
            Busy::Polls(2)
        };
    }

    fn check_data_fault(&mut self, words: u32) {
        if let Some(fault) = &mut self.data_fault {
            if words >= fault.after_words {
                self.interrupts |= fault.interrupt;
                self.data_fault = None;
                self.transfer = Transfer::None;
            } else {
                fault.after_words -= words;
            }
        }
    }

    fn read_fifo(&mut self) -> u32 {
        if !matches!(self.transfer, Transfer::Read) {
            self.interrupts |= FIFO_ERROR;
            return 0;
        }
        let word = u32::from_le_bytes(
            self.sector[self.offset..self.offset + 4]
                .try_into()
                .unwrap(),
        );
        self.advance_fifo();
        word
    }

    fn write_fifo(&mut self, word: u32) {
        // The V3 driver fills the FIFO before issuing the write command.
        if self.irq_control & 16 != 0
            && matches!(self.transfer, Transfer::None)
            && self.prefill.len() < 32
        {
            self.prefill.push(word);
            return;
        }
        if !matches!(self.transfer, Transfer::Write(_)) {
            self.interrupts |= FIFO_ERROR;
            return;
        }
        self.sector[self.offset..self.offset + 4].copy_from_slice(&word.to_le_bytes());
        self.advance_fifo();
    }

    fn advance_fifo(&mut self) {
        self.offset += 4;
        if self.offset == SECTOR_BYTES {
            let write = matches!(self.transfer, Transfer::Write(_));
            if let Transfer::Write(lba) = self.transfer {
                self.image.store(lba, self.sector);
            }
            self.remaining -= 1;
            if self.remaining == 0 {
                self.transfer = Transfer::None;
                self.interrupts |= TRANSFER;
                if self.image.byte_addressed_sd && write && !self.stop_pending {
                    self.begin_busy();
                }
            } else {
                self.offset = 0;
                self.next_sector += 1;
                if matches!(self.transfer, Transfer::Read) {
                    self.sector = self.image.read_sector(self.next_sector).unwrap();
                } else {
                    self.transfer = Transfer::Write(self.next_sector);
                }
            }
        }
        self.check_data_fault(1);
    }
}

#[cfg(test)]
#[test]
fn playback_backing_seeds_both_extents_and_preserves_existing_cards() {
    let header = [0x12; SECTOR_BYTES];
    let signal = [0x23; opendac::signal_store::BYTES];
    let mut playback = [0; opendac::playback_store::BYTES];
    playback[0] = 0x34;
    playback[opendac::playback_store::BYTES - 1] = 0x45;
    let backing = SignalBacking::new(super::image::SignalStore {
        header: &header,
        bytes: &signal,
        playback: Some(&playback),
    });
    let mut card = EmmcImage::formatted_internal_sd();
    backing.populate(&mut card);
    let end = PLAYBACK_STORE_LBA + (playback.len() / SECTOR_BYTES) as u32;
    assert_eq!(card.read_sector(PRIMARY_SLOT_LBA), Some(header));
    assert_eq!(
        card.read_sector(PLAYBACK_STORE_LBA - 1),
        Some([0x23; SECTOR_BYTES])
    );
    for (lba, sector) in (PLAYBACK_STORE_LBA..end).zip(playback.chunks_exact(SECTOR_BYTES)) {
        assert_eq!(card.read_sector(lba).unwrap().as_slice(), sector);
    }
    assert_eq!(card.read_sector(end), Some([0; SECTOR_BYTES]));

    let mut existing = EmmcImage::formatted_internal_sd();
    existing.store(end - 1, [0x56; SECTOR_BYTES]);
    backing.populate(&mut existing);
    assert_eq!(
        existing.read_sector(PRIMARY_SLOT_LBA),
        Some([0; SECTOR_BYTES])
    );
    assert_eq!(
        existing.read_sector(SIGNAL_STORE_LBA),
        Some([0; SECTOR_BYTES])
    );
    assert_eq!(existing.read_sector(end - 1), Some([0x56; SECTOR_BYTES]));
}

#[cfg(test)]
mod tests;
