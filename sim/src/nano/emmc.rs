//! Sparse sector-addressed MMC and polled SDMMC1 PIO for the Nano player.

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
const FIFO_ERROR: u32 = 1 << 11;
const EMPTY: u32 = 1 << 2;
const FULL: u32 = 1 << 3;
const BUSY: u32 = 1 << 9;

const SECTOR_BYTES: usize = 512;
type Sector = [u8; SECTOR_BYTES];
const RCA: u32 = 1 << 16;
const READY_TRAN: u32 = 0x900;
const USER_START: u32 = 471_104;
const SECTORS: u32 = 983_040;
const PARTITION_LEN: u32 = SECTORS - USER_START;
const RESERVED: u32 = 320;
const FAT_SECTORS: u32 = 3936;

/// Host-owned SDMMC1 media. Untouched sectors occupy no storage and read as zero.
pub struct EmmcImage {
    sectors: BTreeMap<u32, Sector>,
}

impl EmmcImage {
    /// Create an empty FAT32 volume with the unshifted Nano eMMC geometry.
    pub fn formatted() -> Self {
        let mut image = Self {
            sectors: BTreeMap::new(),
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

    /// Inspect a physical sector. Returns `None` beyond the advertised capacity.
    pub fn read_sector(&self, lba: u32) -> Option<[u8; 512]> {
        (lba < SECTORS).then(|| self.sectors.get(&lba).copied().unwrap_or([0; SECTOR_BYTES]))
    }

    fn store(&mut self, lba: u32, bytes: Sector) {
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
    power: bool,
    clock: bool,
    divider: u32,
    next_sector: u32,
    block_size: u32,
    byte_count: u32,
    argument: u32,
    command: u32,
    response: u32,
    interrupts: u32,
    transfer: Transfer,
    offset: usize,
    remaining: u32,
    stop_pending: bool,
    sector: Sector,
}

impl Controller {
    pub(super) fn new(image: EmmcImage) -> Self {
        Self {
            image,
            card: Card::Idle,
            power: false,
            clock: false,
            divider: 0,
            next_sector: 0,
            block_size: 0,
            byte_count: 0,
            argument: 0,
            command: 0,
            response: 0,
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
        self.stop_pending = false;
        self.command = 0;
        self.response = 0;
        self.interrupts = 0;
        self.transfer = Transfer::None;
    }

    pub(super) fn read(&mut self, offset: u32) -> u32 {
        match offset {
            CTRL => 0, // Reset completes synchronously.
            8 => self.divider,
            CMD => self.command,
            RESP0 => self.response,
            // Long response upper words describe an unprotected card.
            RINTSTS => self.interrupts,
            STATUS => match self.transfer {
                Transfer::Read => {
                    let words = ((SECTOR_BYTES - self.offset) / 4).min(32) as u32;
                    BUSY | (words << 17) | if words == 32 { FULL } else { 0 }
                }
                Transfer::Write(_) => BUSY | EMPTY,
                Transfer::None if self.stop_pending => BUSY | EMPTY,
                Transfer::None => EMPTY,
            },
            FIFO => self.read_fifo(),
            _ => 0,
        }
    }

    pub(super) fn write(&mut self, offset: u32, value: u32) {
        match offset {
            CTRL if value & 7 != 0 => self.reset(),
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
        if !matches!(self.transfer, Transfer::None) {
            self.interrupts |= DATA_ERROR;
            return;
        }
        if !self.power || !self.clock {
            self.interrupts |= TIMEOUT;
            return;
        }
        let mode = value & (DATA | WRITE);
        if self.stop_pending {
            if value & (63 | DATA | WRITE | (3 << 13)) == (12 | (1 << 14)) && self.argument == 0 {
                self.stop_pending = false;
                self.interrupts |= DONE;
                self.response = READY_TRAN;
            } else {
                self.interrupts |= DATA_ERROR;
            }
            return;
        }
        match (value & 63, mode, &self.card) {
            (0, 0, _) => self.card = Card::Idle,
            (1, 0, Card::Idle | Card::Ready) => {
                self.card = Card::Ready;
                self.response = 0xc0ff_8000; // Ready, sector addressing, supported voltage.
            }
            (2, 0, Card::Ready) => self.card = Card::Identification,
            (3, 0, Card::Identification) if self.argument == RCA => self.card = Card::Standby,
            (9, 0, Card::Standby) if self.argument == RCA => {}
            (7, 0, Card::Standby) if self.argument == RCA => {
                self.card = Card::Transfer;
                self.response = READY_TRAN;
            }
            (13, 0, Card::Transfer) if self.argument == RCA => self.response = READY_TRAN,
            (index @ (8 | 17 | 18 | 24 | 25), _, Card::Transfer) if mode & DATA != 0 => {
                let multi = matches!(index, 18 | 25);
                let count = self.byte_count / 512;
                let expected = if matches!(index, 24 | 25) {
                    DATA | WRITE
                } else {
                    DATA
                };
                if mode != expected
                    || self.block_size != SECTOR_BYTES as u32
                    || !self.byte_count.is_multiple_of(512)
                    || if multi {
                        !(2..=8).contains(&count) || self.argument < USER_START
                    } else {
                        count != 1
                    }
                    || self
                        .argument
                        .checked_add(count)
                        .is_none_or(|end| end > SECTORS)
                    || (index == 8 && self.argument != 0)
                {
                    self.interrupts |= DATA_ERROR;
                    return;
                }
                self.offset = 0;
                self.remaining = count;
                self.next_sector = self.argument;
                self.stop_pending = multi;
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
                        self.sector = self.image.read_sector(self.argument).unwrap();
                        Transfer::Read
                    }
                    _ => Transfer::Write(self.argument),
                };
            }
            _ => {
                // The initial SD SEND_IF_COND (CMD8) and APP_CMD probes time out.
                self.interrupts |= TIMEOUT;
                return;
            }
        }
        self.interrupts |= DONE;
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
            if let Transfer::Write(lba) = self.transfer {
                self.image.store(lba, self.sector);
            }
            self.remaining -= 1;
            if self.remaining == 0 {
                self.transfer = Transfer::None;
                self.interrupts |= TRANSFER;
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
    }
}

#[cfg(test)]
mod tests;
