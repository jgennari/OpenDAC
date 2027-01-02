//! Read-only SDMMC0 and a sparse FAT32 volume backed by in-memory audio files.

use std::collections::{HashMap, HashSet};

const BASE: u32 = 0x6002_0000;
const CTRL: u32 = BASE;
const PWREN: u32 = BASE + 0x04;
const CLKDIV: u32 = BASE + 0x08;
const CLKENA: u32 = BASE + 0x10;
const TMOUT: u32 = BASE + 0x14;
const CTYPE: u32 = BASE + 0x18;
const BLKSIZ: u32 = BASE + 0x1c;
const BYTCNT: u32 = BASE + 0x20;
const INTMASK: u32 = BASE + 0x24;
const CMDARG: u32 = BASE + 0x28;
const CMD: u32 = BASE + 0x2c;
const RESP0: u32 = BASE + 0x30;
const RESP3: u32 = BASE + 0x3c;
const MINTSTS: u32 = BASE + 0x40;
const RAW: u32 = BASE + 0x44;
const STATUS: u32 = BASE + 0x48;
const FIFOTH: u32 = BASE + 0x4c;
const FIFO: u32 = BASE + 0x200;

const CLOCK_UPDATE: u32 = 0x8020_2000;
const CMD_DONE: u32 = 1 << 2;
const DTO: u32 = 1 << 3;
const RX_REQUEST: u32 = 1 << 5;
const RESPONSE_ERROR: u32 = 1 << 1;
const DATA_CRC: u32 = 1 << 7;
const RESPONSE_TIMEOUT: u32 = 1 << 8;
const FIFO_EMPTY: u32 = 1 << 2;
const DATA_FSM_BUSY: u32 = 1 << 10;
const RCA: u32 = 0xabcd_0000;
const READY: u32 = 0x900;
const APP_CMD: u32 = 1 << 5;
// SCR structure 0, SD spec 2.0, and both one-bit and four-bit support.
const SCR: [u8; 8] = [0x02, 0x05, 0, 0, 0, 0, 0, 0];

const SECTOR_SIZE: usize = 512;
const FAT_START: u32 = 32;
const FAT_ENTRIES: u32 = SECTOR_SIZE as u32 / 4;
const ROOT_CLUSTER: u32 = 2;
const EOC: u32 = 0x0fff_ffff;
const MAX_DIR_SLOTS: usize = 65_536;
const SHORT_INVALID: &[u8] = b"\"*+,./:;<=>?[\\]|";
type Sector = [u8; SECTOR_SIZE];

enum ReadData {
    Sectors(Vec<Sector>),
    Scr,
}

impl ReadData {
    fn words(&self) -> usize {
        match self {
            Self::Sectors(sectors) => sectors.len() * SECTOR_SIZE / 4,
            Self::Scr => SCR.len() / 4,
        }
    }

    fn word(&self, index: usize) -> u32 {
        let bytes = match self {
            Self::Sectors(sectors) => sectors.as_flattened(),
            Self::Scr => &SCR,
        };
        let bytes = &bytes[index * 4..][..4];
        u32::from_le_bytes(bytes.try_into().unwrap())
    }
}

struct Paced {
    data: ReadData,
    fetched: usize,
    read: usize,
    word_at: u64,
    word_ticks: u64,
}

/// A virtual card slot. A default slot has no media.
#[derive(Default)]
pub struct Sd {
    pub(super) sector_reads: u64,
    volume: Option<Volume>,
    regs: [u32; 20],
    response: [u32; 4],
    raw: u32,
    fifo: Option<(ReadData, usize)>,
    stop_pending: bool,
    paced: Option<Paced>,
    app_command: bool,
    selected: bool,
    four_bit: bool,
}

impl Sd {
    /// Mount audio files and direct EQ/*.txt presets by slash-separated relative path.
    /// Empty input ejects the card.
    /// A rejected mount leaves the previous card and controller state intact.
    pub fn mount(&mut self, files: Vec<(String, Vec<u8>)>) -> Result<(), String> {
        let volume = if files.is_empty() {
            None
        } else {
            Some(Volume::new(files)?)
        };
        *self = Self {
            volume,
            ..Self::default()
        };
        Ok(())
    }

    // CRU soft reset cancels the controller's in-flight command and FIFO.
    pub(super) fn reset_controller(&mut self) {
        self.regs = [0; 20];
        self.response = [0; 4];
        self.raw = 0;
        self.fifo = None;
        self.paced = None;
        self.stop_pending = false;
    }

    pub(super) fn idle(&self) -> bool {
        !self.stop_pending && !self.read_active() && self.raw == 0
    }

    pub(super) fn card_width(&self) -> u8 {
        if self.four_bit { 4 } else { 1 }
    }

    fn width_matches(&self) -> bool {
        // CTYPE uses bit 0 for four-bit and bit 16 for eight-bit slot 0.
        self.regs[reg_index(CTYPE)] & 0x0001_0001 == u32::from(self.four_bit)
    }

    fn read_active(&self) -> bool {
        self.fifo.is_some()
            || self
                .paced
                .as_ref()
                .is_some_and(|transfer| transfer.read < transfer.data.words())
    }

    #[cfg(test)]
    pub(super) fn remove_during_read(&mut self) -> bool {
        if !self.read_active() {
            return false;
        }
        self.volume = None;
        true
    }

    #[cfg(test)]
    pub(super) fn fault_during_read(&mut self) -> bool {
        if !self.read_active() {
            return false;
        }
        self.raw |= DATA_CRC;
        true
    }

    #[cfg(test)]
    pub(super) fn signal_removal(&mut self) {
        self.volume = None;
    }

    pub fn present(&self) -> bool {
        self.volume.is_some()
    }

    #[cfg(test)]
    pub fn read(&mut self, address: u32) -> u32 {
        self.read_at(address, 0)
    }

    pub(super) fn read_at(&mut self, address: u32, now: u64) -> u32 {
        self.advance(now);
        if address & 3 != 0 {
            return 0;
        }
        match address {
            RESP0..=RESP3 => self.response[((address - RESP0) / 4) as usize],
            MINTSTS => self.raw & self.regs[reg_index(INTMASK)],
            RAW => self.raw,
            STATUS => {
                let fifo = if let Some(paced) = &self.paced {
                    let count = paced.fetched - paced.read;
                    if count != 0 {
                        (count as u32) << 17
                    } else {
                        FIFO_EMPTY
                    }
                } else {
                    self.fifo.as_ref().map_or(FIFO_EMPTY, |(data, read)| {
                        ((data.words() - read).min(SECTOR_SIZE / 4) as u32) << 17
                    })
                };
                fifo | if self.stop_pending { DATA_FSM_BUSY } else { 0 }
            }
            FIFO => self.read_fifo(),
            CTRL | PWREN | CLKDIV | CLKENA | TMOUT | CTYPE | BLKSIZ | BYTCNT | INTMASK | CMDARG
            | FIFOTH => self.regs[reg_index(address)],
            _ => 0,
        }
    }

    #[cfg(test)]
    pub fn write(&mut self, address: u32, value: u32) {
        self.write_at(address, value, 0);
    }

    pub(super) fn write_at(&mut self, address: u32, value: u32, now: u64) {
        self.advance(now);
        match address {
            CTRL => {
                if value & 1 != 0 {
                    self.response = [0; 4];
                    self.raw = 0;
                }
                if value & 3 != 0 {
                    self.fifo = None;
                    self.paced = None;
                    self.stop_pending = false;
                }
                self.regs[reg_index(CTRL)] = value & !7;
            }
            PWREN => {
                self.regs[reg_index(PWREN)] = value;
                if value & 1 == 0 {
                    self.app_command = false;
                    self.selected = false;
                    self.response = [0; 4];
                    self.raw = 0;
                    self.fifo = None;
                    self.paced = None;
                    self.stop_pending = false;
                }
            }
            CLKDIV | CLKENA | TMOUT | CTYPE | BLKSIZ | BYTCNT | INTMASK | CMDARG | FIFOTH => {
                self.regs[reg_index(address)] = value;
            }
            CMD if value & (1 << 31) != 0 && value != CLOCK_UPDATE => self.command(value, now),
            RAW => self.raw &= !value,
            _ => {}
        }
    }

    fn paced_enabled(&self) -> bool {
        self.regs[reg_index(CLKENA)] & 1 != 0 && self.regs[reg_index(CLKDIV)] == 0
    }

    fn advance(&mut self, now: u64) {
        let mut fifo_nonempty = false;
        let mut done = false;
        if let Some(paced) = &mut self.paced {
            loop {
                let occupancy = paced.fetched - paced.read;
                if paced.fetched < paced.data.words() && occupancy < 32 && now >= paced.word_at {
                    paced.fetched += 1;
                    paced.word_at += paced.word_ticks;
                } else {
                    break;
                }
            }
            let occupancy = paced.fetched - paced.read;
            if paced.fetched < paced.data.words() && occupancy >= 32 {
                paced.word_at = paced.word_at.max(now + paced.word_ticks);
            }
            fifo_nonempty = occupancy != 0;
            done = paced.fetched == paced.data.words() && paced.word_at != 0;
            if done {
                paced.word_at = 0;
            }
        }
        if fifo_nonempty {
            self.raw |= RX_REQUEST;
        }
        if done {
            self.raw |= DTO;
        }
    }

    fn command(&mut self, word: u32, now: u64) {
        // CMD12 can additionally set WAIT_PRVDATA_COMPLETE.
        let word = if word == 0xa000_614c {
            0xa000_414c
        } else {
            word
        };
        self.response = [0; 4];
        let was_app = std::mem::take(&mut self.app_command);
        let Some(volume) = &self.volume else {
            self.raw |= RESPONSE_TIMEOUT;
            return;
        };
        if self.regs[reg_index(PWREN)] & self.regs[reg_index(CLKENA)] & 1 == 0 {
            self.raw |= RESPONSE_TIMEOUT;
            return;
        }
        let arg = self.regs[reg_index(CMDARG)];
        if self.read_active() || (self.stop_pending && word != 0xa000_414c) {
            self.raw |= RESPONSE_ERROR;
            return;
        }

        match (word, arg) {
            (0xa000_8100, 0) => {
                // CMD0 resets the card independently of CTYPE.
                self.selected = false;
                self.four_bit = false;
            }
            (0xa000_2148, 0x1aa) => self.response[0] = 0x1aa, // CMD8
            (0xa000_2177, 0) if !self.selected => {
                self.app_command = true;
                self.response[0] = APP_CMD;
            }
            (0xa000_2177, RCA) if self.selected => {
                self.app_command = true;
                self.response[0] = READY | APP_CMD;
            }
            (0xa000_2069, 0x40ff_8000) if was_app && !self.selected => {
                self.response[0] = 0xc0ff_8000;
            }
            (0xa000_2146, width @ (0 | 2)) if was_app && self.selected => {
                self.four_bit = width == 2;
                self.response[0] = READY;
            }
            (0xa000_2373, 0) if was_app && self.selected => {
                let size = SCR.len() as u32;
                if self.regs[reg_index(BLKSIZ)] != size || self.regs[reg_index(BYTCNT)] != size {
                    self.raw |= RESPONSE_ERROR;
                    return;
                }
                if !self.width_matches() {
                    self.response[0] = READY;
                    self.raw |= CMD_DONE | DATA_CRC;
                    return;
                }
                self.response[0] = READY;
                self.start_read(ReadData::Scr, now);
            }
            (0xa000_21c2, 0) => self.response = [1, 2, 3, 4], // CMD2
            (0xa000_2143, 0) => self.response[0] = RCA,       // CMD3
            (0xa000_21c9, RCA) => self.response = volume.csd(), // CMD9
            (0xa000_2147, RCA) => {
                // CMD7
                self.selected = true;
                self.response[0] = READY;
            }
            (0xa000_214d, RCA) if self.selected => self.response[0] = READY, // CMD13
            (0xa000_414c, 0) if self.stop_pending => {
                self.stop_pending = false;
                self.response[0] = READY;
            }
            (0xa000_2351 | 0xa000_2352, lba) if self.selected => {
                let blocks = if word == 0xa000_2352 {
                    let bytes = self.regs[reg_index(BYTCNT)];
                    if !bytes.is_multiple_of(SECTOR_SIZE as u32) {
                        self.raw |= RESPONSE_ERROR;
                        return;
                    }
                    (bytes / SECTOR_SIZE as u32) as usize
                } else {
                    1
                };
                if self.regs[reg_index(BLKSIZ)] != SECTOR_SIZE as u32
                    || (word == 0xa000_2351 && self.regs[reg_index(BYTCNT)] != SECTOR_SIZE as u32)
                    || (word == 0xa000_2352 && !(2..=32).contains(&blocks))
                {
                    self.raw |= RESPONSE_ERROR;
                    return;
                }
                if !self.width_matches() {
                    self.response[0] = READY;
                    self.raw |= CMD_DONE | DATA_CRC;
                    return;
                }
                let mut sectors = Vec::with_capacity(blocks);
                for index in 0..blocks {
                    let Some(sector) = lba
                        .checked_add(index as u32)
                        .and_then(|lba| volume.sector(lba))
                    else {
                        self.raw |= RESPONSE_ERROR;
                        return;
                    };
                    sectors.push(sector);
                    self.sector_reads += 1;
                }
                self.response[0] = READY;
                self.stop_pending = word == 0xa000_2352;
                self.start_read(ReadData::Sectors(sectors), now);
            }
            _ => {
                self.raw |= RESPONSE_ERROR;
                return;
            }
        }
        self.raw |= CMD_DONE;
    }

    fn start_read(&mut self, data: ReadData, now: u64) {
        if self.paced_enabled() {
            self.raw &= !(DTO | RX_REQUEST);
            let word_ticks = 64 / u64::from(self.card_width());
            self.paced = Some(Paced {
                data,
                fetched: 0,
                read: 0,
                // Keep the 64 card clocks of response/start latency at 24 MHz.
                word_at: now.wrapping_add(128 + word_ticks),
                word_ticks,
            });
        } else {
            self.paced = None;
            self.fifo = Some((data, 0));
            self.raw |= DTO | RX_REQUEST;
        }
    }

    fn read_fifo(&mut self) -> u32 {
        if let Some(paced) = &mut self.paced {
            if paced.read >= paced.fetched {
                return 0;
            }
            let word = paced.data.word(paced.read);
            paced.read += 1;
            return word;
        }
        let Some((data, read)) = &mut self.fifo else {
            return 0;
        };
        let word = data.word(*read);
        *read += 1;
        if *read == data.words() {
            self.fifo = None;
        }
        word
    }
}

fn reg_index(address: u32) -> usize {
    ((address - BASE) / 4) as usize
}

struct Extent {
    first: u32,
    end: u32,
    bytes: Vec<u8>,
}

struct Volume {
    fat_sectors: u32,
    total_sectors: u32,
    // Root first, then nonempty files in consecutive cluster ranges.
    extents: Vec<Extent>,
}

#[derive(Default)]
struct Directory {
    bytes: Vec<u8>,
    children: HashMap<String, Option<usize>>,
    aliases: HashSet<[u8; 11]>,
    alias_counter: usize,
}

impl Directory {
    fn child() -> Self {
        let mut dir = Self::default();
        dir.bytes.resize(64, 0);
        dir.bytes[..11].copy_from_slice(b".          ");
        dir.bytes[11] = 0x10;
        dir.bytes[32..43].copy_from_slice(b"..         ");
        dir.bytes[43] = 0x10;
        dir
    }

    fn append(
        &mut self,
        name: &str,
        stem: &str,
        ext: &[u8],
        attr: u8,
        size: u32,
    ) -> Result<usize, String> {
        let alias = short_alias(stem, ext, &mut self.aliases, &mut self.alias_counter);
        if !matches_short_name(name, &alias) {
            let units: Vec<_> = name.encode_utf16().collect();
            append_long_name(&mut self.bytes, &units, &alias);
        }
        let offset = self.bytes.len();
        let mut slot = [0; 32];
        slot[..11].copy_from_slice(&alias);
        slot[11] = attr;
        put32(&mut slot, 28, size);
        self.bytes.extend(slot);
        if self.bytes.len() / 32 >= MAX_DIR_SLOTS {
            return Err("too many FAT directory entries".into());
        }
        Ok(offset)
    }
}

impl Volume {
    fn new(files: Vec<(String, Vec<u8>)>) -> Result<Self, String> {
        let mut dirs = vec![Directory::default()];
        let mut dir_links = Vec::new();
        let mut file_links = Vec::new();

        for (path, bytes) in files {
            let mut parent = 0;
            let mut components = path.split('/').peekable();
            while let Some(name) = components.next() {
                validate_component(name)?;
                let key = name.to_lowercase();
                if components.peek().is_some() {
                    parent = match dirs[parent].children.get(&key) {
                        Some(&Some(index)) => index,
                        Some(None) => {
                            return Err(format!("FAT directory conflicts with file: {path:?}"));
                        }
                        None => {
                            let child = dirs.len();
                            let slot = dirs[parent].append(name, name, b"", 0x10, 0)?;
                            dirs[parent].children.insert(key, Some(child));
                            dirs.push(Directory::child());
                            dir_links.push((parent, slot, child));
                            child
                        }
                    };
                    continue;
                }

                let Some((stem, extension)) = name.rsplit_once('.') else {
                    return Err(format!("expected a WAV, MP3 or FLAC filename: {path:?}"));
                };
                let ext = match extension.to_ascii_uppercase().as_str() {
                    "WAV" => b"WAV",
                    "MP3" => b"MP3",
                    "FLAC" => b"FLA",
                    "TXT"
                        if path.split_once('/').is_some_and(|(dir, file)| {
                            dir.eq_ignore_ascii_case("EQ") && file == name
                        }) =>
                    {
                        b"TXT"
                    }
                    _ => return Err(format!("unsupported virtual SD file {path:?}")),
                };
                if stem.is_empty() || dirs[parent].children.contains_key(&key) {
                    return Err(format!("empty or duplicate FAT filename {path:?}"));
                }
                let size = u32::try_from(bytes.len())
                    .map_err(|_| format!("file exceeds the FAT32 size limit: {path:?}"))?;
                let slot = dirs[parent].append(name, stem, ext, 0x21, size)?;
                dirs[parent].children.insert(key, None);
                if size != 0 {
                    file_links.push((parent, slot, bytes));
                }
                break;
            }
        }

        let mut next = ROOT_CLUSTER;
        let mut extents = Vec::with_capacity(dirs.len() + file_links.len());
        for mut dir in dirs {
            // Reserve an end marker even if the last entry ends on a sector boundary.
            dir.bytes.resize(
                (dir.bytes.len() + 32).div_ceil(SECTOR_SIZE) * SECTOR_SIZE,
                0,
            );
            extents.push(allocate(&mut next, dir.bytes)?);
        }
        for (parent, slot, child) in dir_links {
            let parent_cluster = if parent == 0 {
                0
            } else {
                extents[parent].first
            };
            let child_cluster = extents[child].first;
            put_cluster(&mut extents[parent].bytes, slot, child_cluster);
            put_cluster(&mut extents[child].bytes, 0, child_cluster);
            put_cluster(&mut extents[child].bytes, 32, parent_cluster);
        }
        for (parent, slot, bytes) in file_links {
            let extent = allocate(&mut next, bytes)?;
            put_cluster(&mut extents[parent].bytes, slot, extent.first);
            extents.push(extent);
        }

        let clusters = (next - ROOT_CLUSTER).max(65_525);
        let fat_sectors = (clusters + 2).div_ceil(FAT_ENTRIES);
        Ok(Self {
            fat_sectors,
            total_sectors: FAT_START + fat_sectors + clusters,
            extents,
        })
    }

    fn csd(&self) -> [u32; 4] {
        // CSD v2 with 512-byte blocks and SDHC capacity in 1024-sector units.
        // Start with the capacity advertised by the firmware replay fixture.
        let size = (self.total_sectors.div_ceil(1024) - 1).max(0x1_2345);
        [
            0x1000, // Temporary write protection on the read-only virtual card.
            (size & 0xffff) << 16,
            0x5b59_0000 | (size >> 16),
            0x400e_0000,
        ]
    }

    fn extent(&self, cluster: u32) -> Option<&Extent> {
        let index = self.extents.partition_point(|extent| extent.end <= cluster);
        self.extents.get(index)
    }

    fn sector(&self, lba: u32) -> Option<Sector> {
        if lba >= self.total_sectors {
            return None;
        }
        let mut sector = [0; SECTOR_SIZE];
        let root_lba = FAT_START + self.fat_sectors;
        match lba {
            0 => {
                sector[..11].copy_from_slice(b"\xeb\x58\x90OPENDAC ");
                put16(&mut sector, 11, SECTOR_SIZE as u16);
                sector[13] = 1; // Sectors per cluster.
                put16(&mut sector, 14, FAT_START as u16);
                sector[16] = 1; // One FAT.
                sector[21] = 0xf8;
                put32(&mut sector, 32, self.total_sectors);
                put32(&mut sector, 36, self.fat_sectors);
                put32(&mut sector, 44, ROOT_CLUSTER);
                put16(&mut sector, 48, 0xffff);
                put16(&mut sector, 50, 0xffff);
                sector[66] = 0x29;
                sector[71..90].copy_from_slice(b"OPENDAC SD FAT32   ");
                put16(&mut sector, 510, 0xaa55);
            }
            FAT_START.. if lba < root_lba => {
                let first = (lba - FAT_START) * FAT_ENTRIES;
                for i in 0..FAT_ENTRIES {
                    let cluster = first + i;
                    let link = match cluster {
                        0 => 0x0fff_fff8,
                        1 => EOC,
                        _ => self.extent(cluster).map_or(0, |extent| {
                            if cluster + 1 == extent.end {
                                EOC
                            } else {
                                cluster + 1
                            }
                        }),
                    };
                    put32(&mut sector, (i * 4) as usize, link);
                }
            }
            _ if lba >= root_lba => {
                let cluster = ROOT_CLUSTER + lba - root_lba;
                if let Some(extent) = self.extent(cluster) {
                    let offset = (cluster - extent.first) as usize * SECTOR_SIZE;
                    let bytes = &extent.bytes[offset..];
                    let len = SECTOR_SIZE.min(bytes.len());
                    sector[..len].copy_from_slice(&bytes[..len]);
                }
            }
            _ => {}
        }
        Some(sector)
    }
}

fn validate_component(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.encode_utf16().count() > 255
        || name.chars().any(|ch| {
            ch.is_control()
                || matches!(
                    ch,
                    '\u{ffff}' | '"' | '*' | '/' | ':' | '<' | '>' | '?' | '\\' | '|'
                )
        })
    {
        return Err(format!("invalid FAT path component {name:?}"));
    }
    Ok(())
}

fn allocate(next: &mut u32, bytes: Vec<u8>) -> Result<Extent, String> {
    let first = *next;
    let end = first + bytes.len().div_ceil(SECTOR_SIZE) as u32;
    if end > 0x0fff_fff0 {
        return Err("audio files exceed the FAT32 cluster limit".into());
    }
    *next = end;
    Ok(Extent { first, end, bytes })
}

fn put_cluster(bytes: &mut [u8], slot: usize, cluster: u32) {
    put16(bytes, slot + 20, (cluster >> 16) as u16);
    put16(bytes, slot + 26, cluster as u16);
}

fn short_alias(
    stem: &str,
    extension: &[u8],
    aliases: &mut HashSet<[u8; 11]>,
    counter: &mut usize,
) -> [u8; 11] {
    let valid = |byte: u8| byte.is_ascii_graphic() && !SHORT_INVALID.contains(&byte);
    let mut alias = [b' '; 11];
    alias[8..8 + extension.len()].copy_from_slice(extension);
    if stem.len() <= 8 && stem.bytes().all(valid) {
        alias[..stem.len()].copy_from_slice(stem.as_bytes());
        alias.make_ascii_uppercase();
        if aliases.insert(alias) {
            return alias;
        }
    }

    let mut prefix: Vec<_> = stem.bytes().filter(|&byte| valid(byte)).take(6).collect();
    if prefix.is_empty() {
        prefix.extend(b"FILE");
    }
    prefix.make_ascii_uppercase();
    loop {
        // Every occupied candidate has a different suffix. The directory slot
        // limit keeps the counter below six decimal digits.
        *counter += 1;
        let suffix = format!("~{counter}");
        let len = prefix.len().min(8 - suffix.len());
        alias[..8].fill(b' ');
        alias[..len].copy_from_slice(&prefix[..len]);
        alias[len..len + suffix.len()].copy_from_slice(suffix.as_bytes());
        if aliases.insert(alias) {
            return alias;
        }
    }
}

fn matches_short_name(name: &str, alias: &[u8; 11]) -> bool {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    alias[..8].trim_ascii_end() == stem.as_bytes()
        && alias[8..].trim_ascii_end() == extension.as_bytes()
}

fn append_long_name(directory: &mut Vec<u8>, units: &[u16], alias: &[u8; 11]) {
    let checksum = alias
        .iter()
        .fold(0u8, |sum, &b| sum.rotate_right(1).wrapping_add(b));
    for (index, chunk) in units.chunks(13).enumerate().rev() {
        let mut slot = [0; 32];
        slot[0] = (index + 1) as u8;
        if index + 1 == units.len().div_ceil(13) {
            slot[0] |= 0x40;
        }
        slot[11] = 0x0f;
        slot[13] = checksum;
        let offsets = (1..11).chain(14..26).chain(28..32).step_by(2);
        let encoded = chunk
            .iter()
            .copied()
            .chain([0])
            .chain(std::iter::repeat(0xffff));
        for (offset, unit) in offsets.zip(encoded) {
            put16(&mut slot, offset, unit);
        }
        directory.extend(slot);
    }
}

fn put16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..][..2].copy_from_slice(&value.to_le_bytes());
}

fn put32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..][..4].copy_from_slice(&value.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(sd: &mut Sd, word: u32, arg: u32) {
        sd.write(RAW, u32::MAX);
        sd.write(CMDARG, arg);
        sd.write(CMD, word);
        assert_eq!(sd.read(CMD), 0);
    }

    fn init(sd: &mut Sd) {
        sd.write(CTRL, 7);
        assert_eq!(sd.read(CTRL), 0);
        sd.write(PWREN, 1);
        for (enabled, div) in [(0, 0), (0, 10), (1, 10)] {
            sd.write(CLKENA, enabled);
            sd.write(CLKDIV, div);
            issue(sd, CLOCK_UPDATE, 0);
            assert_eq!(sd.read(RAW), 0);
        }
        for (word, arg, response) in [
            (0xa000_8100, 0, 0),
            (0xa000_2148, 0x1aa, 0x1aa),
            (0xa000_2177, 0, 1 << 5),
            (0xa000_2069, 0x40ff_8000, 0xc0ff_8000),
            (0xa000_21c2, 0, 1),
            (0xa000_2143, 0, RCA),
            (0xa000_21c9, RCA, 0x1000),
            (0xa000_2147, RCA, READY),
            (0xa000_214d, RCA, READY),
        ] {
            issue(sd, word, arg);
            assert_eq!(sd.read(RAW), CMD_DONE);
            assert_eq!(sd.read(RESP0), response);
            if word == 0xa000_21c9 {
                assert_eq!(sd.read(RESP3), 0x400e_0000);
                assert_eq!(sd.read(RESP0 + 4), 0x2345_0000);
            }
        }
        sd.write(CLKDIV, 1);
        sd.write(BLKSIZ, 512);
        sd.write(BYTCNT, 512);
    }

    fn read_sector(sd: &mut Sd, lba: u32) -> Sector {
        issue(sd, 0xa000_2351, lba);
        assert_eq!(sd.read(RAW), CMD_DONE | DTO | RX_REQUEST);
        sd.write(RAW, CMD_DONE);
        let mut bytes = [0; SECTOR_SIZE];
        for (i, word) in bytes.chunks_exact_mut(4).enumerate() {
            assert_eq!(sd.read(STATUS), ((128 - i) as u32) << 17);
            word.copy_from_slice(&sd.read(FIFO).to_le_bytes());
        }
        assert_eq!(sd.read(STATUS), FIFO_EMPTY);
        assert_eq!(sd.read(RAW), DTO | RX_REQUEST);
        sd.write(RAW, DTO | RX_REQUEST);
        assert_eq!(sd.read(RAW), 0);
        bytes
    }

    fn dword(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(bytes[offset..][..4].try_into().unwrap())
    }

    fn cluster(slot: &[u8]) -> u32 {
        let word =
            |offset: usize| u32::from(u16::from_le_bytes(slot[offset..][..2].try_into().unwrap()));
        (word(20) << 16) | word(26)
    }

    fn selected_card() -> Sd {
        let mut sd = Sd::default();
        sd.mount(vec![("CARD.WAV".into(), vec![0x42])]).unwrap();
        init(&mut sd);
        sd
    }

    fn app_cmd(sd: &mut Sd) {
        issue(sd, 0xa000_2177, RCA);
        assert_eq!(sd.read(RAW), CMD_DONE);
        assert_eq!(sd.read(RESP0), READY | APP_CMD);
    }

    fn set_card_width(sd: &mut Sd, arg: u32) {
        app_cmd(sd);
        issue(sd, 0xa000_2146, arg);
        assert_eq!(sd.read(RAW), CMD_DONE);
        assert_eq!(sd.read(RESP0), READY);
    }

    #[test]
    fn reads_scr_and_round_trips_between_one_bit_and_four_bits() {
        let mut sd = selected_card();
        let one_bit = read_sector(&mut sd, 0);

        sd.write(BLKSIZ, 8);
        sd.write(BYTCNT, 8);
        app_cmd(&mut sd);
        issue(&mut sd, 0xa000_2373, 0);
        assert_eq!(sd.read(RAW), CMD_DONE | DTO | RX_REQUEST);
        assert_eq!(sd.read(RESP0), READY);
        assert_eq!(sd.read(STATUS), 2 << 17);
        assert_eq!(sd.read(FIFO), 0x0000_0502);
        assert_eq!(sd.read(STATUS), 1 << 17);
        assert_eq!(sd.read(FIFO), 0);
        assert_eq!(sd.read(STATUS), FIFO_EMPTY);
        assert_eq!(sd.sector_reads, 1);

        sd.write(BLKSIZ, 512);
        sd.write(BYTCNT, 512);
        set_card_width(&mut sd, 2);
        assert_eq!(sd.card_width(), 4);
        assert_eq!(sd.read(CTYPE), 0);
        sd.write(CTYPE, 1);
        assert_eq!(read_sector(&mut sd, 0), one_bit);

        set_card_width(&mut sd, 0);
        assert_eq!(sd.card_width(), 1);
        assert_eq!(sd.read(CTYPE), 1);
        sd.write(CTYPE, 0);
        assert_eq!(read_sector(&mut sd, 0), one_bit);
    }

    #[test]
    fn paces_scr_at_native_clock_in_both_widths() {
        let mut sd = selected_card();
        sd.write(CLKDIV, 0);
        sd.write(BLKSIZ, 8);
        sd.write(BYTCNT, 8);
        for (arg, host, word_ticks, start) in [(0, 0, 64, 1_000), (2, 1, 16, 2_000)] {
            set_card_width(&mut sd, arg);
            sd.write(CTYPE, host);
            app_cmd(&mut sd);
            sd.write_at(RAW, u32::MAX, start);
            sd.write_at(CMDARG, 0, start);
            sd.write_at(CMD, 0xa000_2373, start);
            assert_eq!(sd.read_at(RAW, start), CMD_DONE);
            let first = start + 128 + word_ticks;
            assert_eq!(sd.read_at(STATUS, first - 1), FIFO_EMPTY);
            assert_eq!(sd.read_at(STATUS, first), 1 << 17);
            assert_eq!(sd.read_at(FIFO, first), 0x0000_0502);
            let last = first + word_ticks;
            assert_eq!(sd.read_at(RAW, last - 1) & DTO, 0);
            assert_eq!(sd.read_at(STATUS, last), 1 << 17);
            assert_eq!(sd.read_at(FIFO, last), 0);
            assert_eq!(sd.read_at(RAW, last), CMD_DONE | DTO | RX_REQUEST);
            assert_eq!(sd.read_at(STATUS, last), FIFO_EMPTY);
        }
    }

    #[test]
    fn rejects_invalid_application_commands_and_consumes_the_prefix() {
        let mut sd = selected_card();
        sd.write(BLKSIZ, 8);
        sd.write(BYTCNT, 8);
        for arg in [0, RCA >> 1] {
            issue(&mut sd, 0xa000_2177, arg);
            assert_eq!(sd.read(RAW), RESPONSE_ERROR);
            issue(&mut sd, 0xa000_2373, 0);
            assert_eq!(sd.read(RAW), RESPONSE_ERROR);
        }
        issue(&mut sd, 0xa000_2146, 2);
        assert_eq!(sd.read(RAW), RESPONSE_ERROR);
        app_cmd(&mut sd);
        issue(&mut sd, 0xa000_2146, 1);
        assert_eq!(sd.read(RAW), RESPONSE_ERROR);
        issue(&mut sd, 0xa000_2146, 2);
        assert_eq!(sd.read(RAW), RESPONSE_ERROR);

        for (block_size, byte_count, arg) in [(8, 8, 1), (512, 8, 0), (8, 512, 0)] {
            sd.write(BLKSIZ, block_size);
            sd.write(BYTCNT, byte_count);
            app_cmd(&mut sd);
            issue(&mut sd, 0xa000_2373, arg);
            assert_eq!(sd.read(RAW), RESPONSE_ERROR);
            assert_eq!(sd.read(STATUS), FIFO_EMPTY);
        }
        assert_eq!(sd.card_width(), 1);
        issue(&mut sd, 0xa000_8100, 0);
        issue(&mut sd, 0xa000_2177, RCA);
        assert_eq!(sd.read(RAW), RESPONSE_ERROR);
        issue(&mut sd, 0xa000_2177, 0);
        assert_eq!(sd.read(RESP0), APP_CMD);
        issue(&mut sd, 0xa000_2146, 2);
        assert_eq!(sd.read(RAW), RESPONSE_ERROR);
    }

    #[test]
    fn mismatched_width_rejects_data_and_cmd0_resets_only_the_card_width() {
        let mut sd = selected_card();
        for (host, card_arg) in [(1, 0), (0, 2), (1 << 16, 2)] {
            sd.write(CTYPE, host);
            set_card_width(&mut sd, card_arg);
            for (word, byte_count) in [(0xa000_2351, 512), (0xa000_2352, 1024)] {
                sd.write(BYTCNT, byte_count);
                issue(&mut sd, word, 0);
                assert_eq!(sd.read(RAW), CMD_DONE | DATA_CRC);
                assert_eq!(sd.read(STATUS), FIFO_EMPTY);
            }
            sd.write(BLKSIZ, 8);
            sd.write(BYTCNT, 8);
            app_cmd(&mut sd);
            issue(&mut sd, 0xa000_2373, 0);
            assert_eq!(sd.read(RAW), CMD_DONE | DATA_CRC);
            assert_eq!(sd.read(STATUS), FIFO_EMPTY);
            sd.write(BLKSIZ, 512);
        }
        assert_eq!(sd.sector_reads, 0);
        sd.reset_controller();
        assert_eq!(sd.card_width(), 4);
        assert_eq!(sd.read(CTYPE), 0);
        sd.write(CTYPE, 1);
        sd.write(PWREN, 1);
        sd.write(CLKENA, 1);
        issue(&mut sd, 0xa000_8100, 0);
        assert_eq!(sd.read(RAW), CMD_DONE);
        assert_eq!(sd.card_width(), 1);
        assert_eq!(sd.read(CTYPE), 1);
        sd.write(CTYPE, 0);
        init(&mut sd);
        assert_eq!(&read_sector(&mut sd, 0)[510..], &[0x55, 0xaa]);
    }

    #[test]
    fn nested_directories_and_audio_are_readable_over_mmio() {
        let mut sd = Sd::default();
        sd.mount(vec![
            ("MUSIC/Live Set/SONG.WAV".into(), vec![0xa5; 513]),
            ("MUSIC/Live Set/SONG.MP3".into(), vec![0x11]),
            ("MUSIC/ALBUM.FLAC".into(), vec![0x22]),
            ("SONG.WAV".into(), vec![0x33]),
        ])
        .unwrap();
        init(&mut sd);

        let boot = read_sector(&mut sd, 0);
        assert_eq!(&boot[510..], &[0x55, 0xaa]);
        let root_lba = FAT_START + dword(&boot, 36);
        let root = read_sector(&mut sd, root_lba);
        assert_eq!(&root[..12], b"MUSIC      \x10");
        let music_cluster = cluster(&root[..32]);
        let music = read_sector(&mut sd, root_lba + music_cluster - 2);
        assert_eq!(cluster(&music[..32]), music_cluster);
        assert_eq!(cluster(&music[32..64]), 0);
        assert_eq!(music[64], 0x41); // Long filename slot for Live Set.
        assert_eq!(&music[96..108], b"LIVESE~1   \x10");
        let concert_cluster = cluster(&music[96..128]);
        assert_eq!(&music[160..171], b"ALBUM   FLA");
        let flac = cluster(&music[160..192]);
        let concert = read_sector(&mut sd, root_lba + concert_cluster - 2);
        assert_eq!(cluster(&concert[32..64]), music_cluster);
        assert_eq!(&concert[64..75], b"SONG    WAV");
        assert_eq!(&concert[96..107], b"SONG    MP3");
        let wav = cluster(&concert[64..96]);
        let mp3 = cluster(&concert[96..128]);
        let fat = read_sector(&mut sd, FAT_START);
        assert_eq!(dword(&fat, wav as usize * 4), wav + 1);
        assert_eq!(dword(&fat, (wav + 1) as usize * 4), EOC);
        assert_eq!(
            read_sector(&mut sd, root_lba + wav - 2),
            [0xa5; SECTOR_SIZE]
        );
        let tail = read_sector(&mut sd, root_lba + wav - 1);
        assert_eq!(tail[0], 0xa5);
        assert!(tail[1..].iter().all(|&byte| byte == 0));
        assert_eq!(read_sector(&mut sd, root_lba + mp3 - 2)[0], 0x11);
        assert_eq!(read_sector(&mut sd, root_lba + flac - 2)[0], 0x22);
        assert_eq!(
            read_sector(&mut sd, root_lba + cluster(&root[32..64]) - 2)[0],
            0x33
        );
    }

    #[test]
    fn direct_eq_text_files_are_readable_on_virtual_sd() {
        let mut sd = Sd::default();
        let text = b"Preamp: -6.0 dB\nFilter 1: ON PK Fc 90 Hz Gain -4.5 dB Q 1.0\n";
        sd.mount(vec![("eQ/PRESET.tXt".into(), text.to_vec())])
            .unwrap();
        init(&mut sd);
        let root_lba = FAT_START + dword(&read_sector(&mut sd, 0), 36);
        let root = read_sector(&mut sd, root_lba);
        let eq = root
            .chunks_exact(32)
            .find(|slot| &slot[..11] == b"EQ         ")
            .unwrap();
        let presets = read_sector(&mut sd, root_lba + cluster(eq) - ROOT_CLUSTER);
        let preset = presets
            .chunks_exact(32)
            .find(|slot| &slot[..11] == b"PRESET  TXT")
            .unwrap();
        assert_eq!(dword(preset, 28), text.len() as u32);
        let data = read_sector(&mut sd, root_lba + cluster(preset) - ROOT_CLUSTER);
        assert_eq!(&data[..text.len()], text);
        for path in ["PRESET.TXT", "OTHER/PRESET.TXT", "EQ/SUB/PRESET.TXT"] {
            assert!(sd.mount(vec![(path.into(), Vec::new())]).is_err(), "{path}");
        }
    }

    #[test]
    fn rejects_writes_and_preserves_card_on_failed_mount_then_ejects() {
        let mut sd = Sd::default();
        assert!(!sd.present());
        sd.mount(vec![("OK.WAV".into(), vec![0x42])]).unwrap();
        init(&mut sd);
        issue(&mut sd, 0xa000_2758, 545); // CMD24 write single block.
        assert_eq!(sd.read(RAW), RESPONSE_ERROR);
        sd.write(FIFO, u32::MAX);
        assert_eq!(read_sector(&mut sd, 545)[0], 0x42);
        issue(&mut sd, 0xa000_2351, u32::MAX);
        assert_eq!(sd.read(RAW), RESPONSE_ERROR);
        assert!(sd.mount(vec![("MUSIC/../NO.WAV".into(), vec![])]).is_err());
        assert!(sd.present());
        assert_eq!(read_sector(&mut sd, 545)[0], 0x42);

        issue(&mut sd, 0xa000_2351, 545);
        sd.mount(Vec::new()).unwrap();
        assert!(!sd.present());
        assert_eq!(sd.read(STATUS), FIFO_EMPTY);
        assert_eq!(sd.read(RAW), 0);
        issue(&mut sd, 0xa000_2148, 0x1aa);
        assert_eq!(sd.read(RAW), RESPONSE_TIMEOUT);
    }

    #[test]
    fn reads_two_contiguous_sectors_and_requires_stop() {
        let mut sd = Sd::default();
        let bytes = [vec![0x42; 512], vec![0x24; 512]].concat();
        sd.mount(vec![("PAIR.WAV".into(), bytes.clone())]).unwrap();
        init(&mut sd);
        let file_lba = FAT_START + dword(&read_sector(&mut sd, 0), 36) + 1;

        sd.write(BYTCNT, 1024);
        issue(&mut sd, 0xa000_2352, file_lba);
        assert_eq!(sd.read(RAW), CMD_DONE | DTO | RX_REQUEST);
        let actual: Vec<_> = (0..256).flat_map(|_| sd.read(FIFO).to_le_bytes()).collect();
        assert_eq!(actual, bytes);
        assert_eq!(sd.read(STATUS), FIFO_EMPTY | DATA_FSM_BUSY);
        issue(&mut sd, 0xa000_214d, RCA);
        assert_eq!(sd.read(RAW), RESPONSE_ERROR);
        issue(&mut sd, 0xa000_414c, 0);
        assert_eq!(sd.read(RAW), CMD_DONE);
        assert_eq!(sd.read(STATUS), FIFO_EMPTY);
        issue(&mut sd, 0xa000_214d, RCA);
        assert_eq!(sd.read(RESP0), READY);

        issue(&mut sd, 0xa000_2759, file_lba);
        assert_eq!(sd.read(RAW), RESPONSE_ERROR);
        sd.write(BYTCNT, 512);
        assert_eq!(read_sector(&mut sd, file_lba), [0x42; 512]);
    }

    #[test]
    fn cmd18_accepts_two_through_32_sectors_only() {
        let mut sd = Sd::default();
        sd.mount(vec![("BLOCKS.WAV".into(), vec![0x5a; 10 * SECTOR_SIZE])])
            .unwrap();
        init(&mut sd);
        for blocks in [1usize, 2, 8, 32, 33] {
            sd.write(BYTCNT, (blocks * SECTOR_SIZE) as u32);
            issue(&mut sd, 0xa000_2352, 545);
            if (2..=32).contains(&blocks) {
                assert_eq!(sd.read(RAW), CMD_DONE | DTO | RX_REQUEST);
                for _ in 0..blocks * SECTOR_SIZE / 4 {
                    sd.read(FIFO);
                }
                sd.write(RAW, DTO | RX_REQUEST);
                issue(&mut sd, 0xa000_414c, 0);
                assert_eq!(sd.read(RAW), CMD_DONE);
            } else {
                assert_eq!(sd.read(RAW), RESPONSE_ERROR);
            }
        }
        sd.write(BYTCNT, 512);
        assert_eq!(read_sector(&mut sd, 545)[0], 0x5a);
    }

    #[test]
    fn paced_native_reads_fill_fifo_at_24_mhz_cadence() {
        let files = || {
            vec![(
                "A.WAV".to_string(),
                (0..513u32).map(|i| (i * 37) as u8).collect(),
            )]
        };
        let mut reference = Sd::default();
        reference.mount(files()).unwrap();
        init(&mut reference);
        let sector = read_sector(&mut reference, 0);
        let expected: Vec<u32> = sector
            .chunks_exact(4)
            .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
            .collect();

        let mut sd = Sd::default();
        sd.mount(files()).unwrap();
        init(&mut sd);
        sd.write_at(CLKDIV, 0, 0);
        sd.write_at(CLKENA, 1, 0);
        let start = 1_000u64;
        sd.write_at(RAW, u32::MAX, start);
        sd.write_at(CMDARG, 0, start);
        sd.write_at(CMD, 0xa000_2351, start);
        assert_eq!(sd.read_at(RAW, start), CMD_DONE);
        assert_eq!(sd.read_at(STATUS, start), FIFO_EMPTY);
        assert_eq!(sd.read_at(FIFO, start), 0);

        let first_at = start + 128 + 64;
        assert_eq!(sd.read_at(STATUS, first_at - 1), FIFO_EMPTY);
        assert_eq!(sd.read_at(STATUS, first_at), 1 << 17);
        assert_ne!(sd.read_at(RAW, first_at) & RX_REQUEST, 0);
        assert_eq!(sd.read_at(RAW, first_at) & DTO, 0);
        let mut words = vec![sd.read_at(FIFO, first_at)];
        assert_eq!(words[0], expected[0]);
        // Reading the only word does not clear the request latch immediately.
        assert_ne!(sd.read_at(RAW, first_at) & RX_REQUEST, 0);

        // With no consumer the FIFO fills to 32 words and stops.
        let full_at = first_at + 64 * 40;
        assert_eq!(sd.read_at(STATUS, full_at), 32 << 17);
        assert_eq!(sd.read_at(RAW, full_at) & DTO, 0);
        words.push(sd.read_at(FIFO, full_at));
        assert_eq!(words.last(), Some(&expected[1]));
        assert_eq!(sd.read_at(STATUS, full_at + 63), 31 << 17);
        assert_eq!(sd.read_at(STATUS, full_at + 64), 32 << 17);
        let mut now = full_at + 64;
        while words.len() < 128 {
            let status = sd.read_at(STATUS, now);
            if status == FIFO_EMPTY {
                now += 16;
                continue;
            }
            words.push(sd.read_at(FIFO, now));
        }
        assert_eq!(words, expected);
        let raw = sd.read_at(RAW, now);
        assert_ne!(raw & DTO, 0);
        assert_ne!(raw & RX_REQUEST, 0);
        sd.write_at(RAW, u32::MAX, now);
        assert_eq!(sd.read_at(RAW, now), 0);
    }
}
