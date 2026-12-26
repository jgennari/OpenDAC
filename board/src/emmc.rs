//! SDMMC1 on the Nano. Only the validated FAT32 partition is addressable.
//! Controller setup follows RKNanoD TRM chapters 3, 4 and 11.

use crate::sd::Registers;

const BASE: u32 = 0x6003_0000;
const CTRL: u32 = BASE;
const PWREN: u32 = BASE + 0x04;
const CLKENA: u32 = BASE + 0x10;
const CTYPE: u32 = BASE + 0x18;
const BLKSIZ: u32 = BASE + 0x1c;
const BYTCNT: u32 = BASE + 0x20;
const CMDARG: u32 = BASE + 0x28;
const CMD: u32 = BASE + 0x2c;
const RESP0: u32 = BASE + 0x30;
const RINTSTS: u32 = BASE + 0x44;
const STATUS: u32 = BASE + 0x48;
const FIFO: u32 = BASE + 0x200;
const START: u32 = 1 << 31;
const DONE: u32 = 1 << 2;
const TRANSFER: u32 = 1 << 3;
const FAULTS: u32 = 0xbfc2;
const EMPTY: u32 = 1 << 2;
const FULL: u32 = 1 << 3;
const BUSY: u32 = (1 << 9) | (1 << 10);
const POLLS: usize = 1_000_000;
const COMMAND_US: u32 = 20_000;
const DATA_US: u32 = 100_000;
// Flash programming can outlast a data transfer. Keep a separate bound
// while the card holds DAT0 low or reports PRG via SEND_STATUS.
const PROGRAM_US: u32 = 500_000;
pub const USER_START: u32 = 471_104;
pub const USER_END: u32 = 983_040;
const MBR: u32 = USER_START - 64;
const LOADER_OFFSET: u32 = 8192;
const PARTITION_LEN: u32 = USER_END - USER_START;
const CRU: u32 = 0x4018_0000;
const RCA: u32 = 1 << 16;

/// Controller-1 session with a verified user-area geometry.
/// The caller must serialize all access to SDMMC1 and retain its power and mux.
pub struct Emmc<R> {
    regs: R,
    sectors: u32,
    rca: u32,
    byte_addressed: bool,
    partition: u32,
    active: bool,
}

impl<R: Registers> Emmc<R> {
    fn clear(&mut self, address: u32, mask: u32) -> Option<()> {
        let start = self.regs.now_us();
        for _ in 0..POLLS {
            if self.regs.read32(address) & mask == 0 {
                return Some(());
            }
            if self.regs.now_us().wrapping_sub(start) >= 5000 {
                break;
            }
        }
        None
    }

    fn clock(&mut self, divider: u32) -> Option<()> {
        for (address, value) in [(CLKENA, 0), (BASE + 8, divider), (CLKENA, 1)] {
            self.regs.write32(address, value);
            self.regs.write32(CMD, 0x8020_2000);
            self.clear(CMD, START)?;
            if self.regs.read32(RINTSTS) & FAULTS != 0 {
                return None;
            }
        }
        Some(())
    }

    /// A missing controller in the simulator returns zero. Probe before
    /// offering a source choice on a board with only removable storage.
    pub fn present(regs: &mut R) -> bool {
        regs.write32(CRU + 0x98, 1 << 28);
        regs.read32(STATUS) != 0
    }

    /// The stock controller setup deasserts the shared SD reset. Never
    /// assert it here because USB may already own a live SDMMC0 session.
    pub fn open(regs: R) -> Option<Self> {
        Self::probe(regs, &mut [0; 4])
    }

    /// Diagnostic fields are stage, capacity, controller interrupts and
    /// status. No user bytes, CID or raw addresses are exported.
    pub fn probe(regs: R, metrics: &mut [u32; 4]) -> Option<Self> {
        Self::open_mode(regs, metrics, false)
    }

    pub fn open_file(regs: R) -> Option<Self> {
        Self::open_mode(regs, &mut [0; 4], true)
    }

    fn open_mode(mut regs: R, metrics: &mut [u32; 4], file: bool) -> Option<Self> {
        *metrics = [0x100, 0, 0, 0];
        regs.write32(CRU + 0xc4, 0x0002_0000);
        if !Self::present(&mut regs) {
            return None;
        }
        regs.write32(CRU + 0x84, 1 << 25);
        regs.write32(CRU + 0x30, 0x9f00_8000);
        // GPIO0A0..3 = eMMC power enable, clock, command and D0.
        // GPIO1B3 is the dedicated active-low reset output, held high.
        regs.write32(BASE + 0x78, 1);
        regs.write32(PWREN, 1);
        regs.write32(0x5001_0000, 0x00ff_0055);
        regs.write32(0x5001_0024, 0x00c0_0040);
        let mut this = Self {
            regs,
            sectors: 0,
            rca: RCA,
            byte_addressed: false,
            partition: USER_START,
            active: false,
        };
        if this.identify(metrics, file).is_none() {
            metrics[2] = this.regs.read32(RINTSTS);
            metrics[3] = this.regs.read32(STATUS);
            this.regs.write32(BASE + 0x24, 0);
            this.regs.write32(CTRL, 7);
            this.clear(CTRL, 7)?;
            this.regs.write32(CRU + 0x84, 0x0200_0200);
            return None;
        }
        Some(this)
    }

    fn identify(&mut self, metrics: &mut [u32; 4], file: bool) -> Option<()> {
        metrics[0] = 0x101;
        self.regs.write32(BASE + 0x24, 0);
        self.regs.write32(CTRL, 7);
        self.clear(CTRL, 7)?;
        self.regs.write32(RINTSTS, 0xffff);
        self.regs.write32(CTYPE, 0);
        self.regs.write32(BASE + 0x14, 0xffff_ff40);
        self.regs.write32(BASE + 0x4c, 0x300f_0010);
        self.regs.write32(PWREN, 1);
        metrics[0] = 0x102;
        self.clock(30)?;
        let at = self.regs.now_us();
        for _ in 0..POLLS {
            if self.regs.now_us().wrapping_sub(at) >= 20_000 {
                break;
            }
        }
        metrics[0] = 0x103;
        self.command(0, 0, false, false).ok()?;
        // Stock probes SD first on controller 1. CMD8 can time out for
        // legacy SD and MMC, so distinguish them with APP_CMD.
        metrics[0] = 0x120;
        let v2 = match self.discovery(8, 0x1aa)? {
            Some(0x1aa) => true,
            None => false,
            _ => return None,
        };
        metrics[0] = 0x121;
        let sd = match self.discovery(55, 0)? {
            Some(r) if r & 32 != 0 => true,
            None if !v2 => false,
            _ => return None,
        };
        metrics[0] = if sd { 0x122 } else { 0x104 };
        let began = self.regs.now_us();
        let mut ready = false;
        for attempt in 0..2048 {
            let ocr = if sd {
                if attempt != 0 && self.command(55, 0, false, false).ok()? & 32 == 0 {
                    return None;
                }
                self.command(41, if v2 { 0x40ff_8000 } else { 0xff_8000 }, false, false)
                    .ok()?
            } else {
                self.command(1, 0x40ff_8000, false, false).ok()?
            };
            if ocr & (1 << 31) != 0 {
                if ocr & 0xff_8000 == 0 {
                    return None;
                }
                self.byte_addressed = ocr & (1 << 30) == 0;
                ready = true;
                break;
            }
            if self.regs.now_us().wrapping_sub(began) > 1_100_000 {
                break;
            }
            let at = self.regs.now_us();
            for _ in 0..50000 {
                if self.regs.now_us().wrapping_sub(at) >= 500 {
                    break;
                }
            }
        }
        if !ready {
            return None;
        }
        metrics[0] = 0x105;
        self.command(2, 0, false, false).ok()?;
        metrics[0] = 0x106;
        if sd {
            self.rca = assigned_rca(self.command(3, 0, false, false).ok()?)?;
        } else {
            self.command(3, RCA, false, false).ok()?;
        }
        metrics[0] = 0x107;
        self.command(9, self.rca, false, false).ok()?;
        let csd = [
            self.regs.read32(RESP0),
            self.regs.read32(RESP0 + 4),
            self.regs.read32(RESP0 + 8),
        ];
        let high = self.regs.read32(RESP0 + 12);
        let structure = high >> 30;
        let speed = high as u8;
        if csd[0] & 0x3000 != 0 {
            return None;
        }
        metrics[0] = 0x108;
        self.command(7, self.rca, false, false).ok()?;
        let mut buf = [0; 512];
        if !sd {
            metrics[0] = 0x109;
            self.command(8, 0, true, false).ok()?;
            metrics[0] = 0x10a;
            self.read_data(&mut buf).ok()?;
            // No partition switching, cached writes or non-512-byte data sectors.
            metrics[0] = 0x10b;
            if buf[179] & 7 != 0 || buf[33] & 1 != 0 || buf[61] & 1 != 0 {
                return None;
            }
        }
        metrics[0] = 0x10c;
        // This internal SD layout is standard capacity only.
        if sd && (!self.byte_addressed || structure != 0) {
            return None;
        }
        self.sectors = if self.byte_addressed {
            self.command(16, 512, false, false).ok()?;
            let size = ((csd[2] & 1023) << 2) | (csd[1] >> 30);
            let shift = ((csd[1] >> 15) & 7) + 2 + ((csd[2] >> 16) & 15);
            u32::try_from(((u64::from(size) + 1) << shift) / 512).ok()?
        } else {
            u32::from_le_bytes(buf[212..216].try_into().ok()?)
        };
        metrics[1] = self.sectors;
        metrics[0] = 0x10d;
        if self.sectors < USER_END - LOADER_OFFSET {
            return None;
        }
        metrics[0] = 0x10e;
        self.clock(1)?;
        // The Loader may already include the stock 8192-sector bias.
        // Only one predetermined layout may match. Disk bytes never pick
        // a physical address, even for reads during identification.
        let mut selected = None;
        for base in [MBR, MBR - LOADER_OFFSET] {
            if base + 64 + PARTITION_LEN > self.sectors {
                continue;
            }
            metrics[0] = 0x10f;
            self.fetch(base, &mut buf).ok()?;
            if !valid_mbr(&buf) {
                continue;
            }
            if selected.is_some() {
                metrics[0] = 0x113;
                return None;
            }
            for lba in [base + 64, base + 70] {
                metrics[0] = 0x111;
                self.fetch(lba, &mut buf).ok()?;
                metrics[0] = 0x112;
                if !valid_boot(&buf) {
                    return None;
                }
            }
            selected = Some(base + 64);
        }
        metrics[0] = 0x110;
        self.partition = selected?;
        // SD CSD TRAN_SPEED 0x32 indicates 25 MHz. Keep other devices at 12 MHz.
        if file && sd && speed == 0x32 && self.clock_mhz() == 12 {
            self.enable_file_clock(&mut buf)?;
        }
        self.active = true;
        Some(())
    }

    fn enable_file_clock(&mut self, buf: &mut [u8; 512]) -> Option<()> {
        self.wait_idle().ok()?;
        self.clock(0)?;
        if self.clock_mhz() != 24 {
            return None;
        }
        for lba in [self.partition, self.partition + 6] {
            self.fetch(lba, buf).ok()?;
            if !valid_boot(buf) {
                return None;
            }
        }
        Some(())
    }

    fn address(&self, sector: u32) -> u32 {
        if self.byte_addressed {
            sector * 512
        } else {
            sector
        }
    }

    fn fetch(&mut self, sector: u32, out: &mut [u8; 512]) -> Result<(), ()> {
        self.command(17, self.address(sector), true, false)?;
        self.read_data(out)
    }

    /// Nominal transfer clock from the active controller divider.
    pub fn clock_mhz(&mut self) -> u8 {
        match self.regs.read32(BASE + 8) {
            0 => 24,
            1 => 12,
            _ => 0,
        }
    }

    pub fn start(&self) -> u32 {
        self.partition
    }

    /// Read one physical sector inside the verified internal music window.
    pub fn read(&mut self, physical: u32, out: &mut [u8; 512]) -> bool {
        if !self.allowed(physical) {
            return false;
        }
        self.fetch(physical, out).is_ok()
    }

    /// Write one physical sector inside the fixed internal music window.
    pub fn write(&mut self, physical: u32, data: &[u8; 512]) -> bool {
        if !self.allowed(physical) {
            return false;
        }
        self.command(24, self.address(physical), true, true).is_ok()
            && self.write_data(data).is_ok()
            && self.program_complete()
    }

    fn program_complete(&mut self) -> bool {
        let start = self.regs.now_us();
        for _ in 0..POLLS {
            if self.regs.now_us().wrapping_sub(start) >= PROGRAM_US {
                break;
            }
            let Ok(status) = self.command(13, self.rca, false, false) else {
                return false;
            };
            match status & 0x1f00 {
                0x900 => return true,      // TRAN and READY_FOR_DATA
                0xe00 | 0x800 => continue, // PRG or TRAN without READY
                _ => return false,
            }
        }
        false
    }

    /// Stop the card clock and invalidate this session. Does not change power or pins.
    pub fn release(&mut self) -> bool {
        if !self.active {
            return false;
        }
        self.active = false;
        if self.wait_idle().is_err() {
            return false;
        }
        self.regs.write32(CLKENA, 0);
        self.regs.write32(CMD, 0x8020_2000);
        self.clear(CMD, START).is_some() && self.regs.read32(RINTSTS) & FAULTS == 0
    }

    fn allowed(&self, sector: u32) -> bool {
        self.active
            && matches!(self.partition, USER_START | 462_912)
            && sector
                .checked_sub(self.partition)
                .is_some_and(|v| v < PARTITION_LEN)
            && sector < self.sectors
    }

    fn discovery(&mut self, index: u32, arg: u32) -> Option<Option<u32>> {
        match self.command(index, arg, false, false) {
            Ok(value) => Some(Some(value)),
            Err(()) if self.regs.read32(RINTSTS) & FAULTS == 1 << 8 => {
                // A response timeout is expected for an unsupported probe.
                self.clear(CMD, START)?;
                self.regs.write32(RINTSTS, 0xffff);
                Some(None)
            }
            Err(()) => None,
        }
    }

    fn command(&mut self, index: u32, arg: u32, data: bool, write: bool) -> Result<u32, ()> {
        self.wait_idle()?;
        if self.regs.read32(RINTSTS) & FAULTS != 0 {
            return Err(());
        }
        self.regs.write32(RINTSTS, 0xffff);
        if data {
            self.regs.write32(BLKSIZ, 512);
            self.regs.write32(BYTCNT, 512);
        }
        self.regs.write32(CMDARG, arg);
        let response = if index == 0 { 0 } else { 1 << 6 | 1 << 13 };
        let crc = if matches!(index, 0 | 1 | 41) {
            0
        } else {
            1 << 8
        };
        let long = if matches!(index, 2 | 9) { 1 << 7 } else { 0 };
        let mode = if data { 1 << 9 } else { 0 } | if write { 1 << 10 } else { 0 };
        self.regs.write32(
            CMD,
            0xa000_0000
                | if index == 0 { 1 << 15 } else { 0 }
                | response
                | crc
                | long
                | mode
                | index,
        );
        let start = self.regs.now_us();
        for _ in 0..POLLS {
            let cmd = self.regs.read32(CMD);
            let raw = self.regs.read32(RINTSTS);
            if raw & FAULTS != 0 {
                return Err(());
            }
            if cmd & START == 0 && raw & DONE != 0 {
                let result = self.regs.read32(RESP0);
                self.regs.write32(RINTSTS, DONE);
                if response_error(index, arg, data, result) {
                    return Err(());
                }
                return Ok(result);
            }
            if self.regs.now_us().wrapping_sub(start) >= COMMAND_US {
                break;
            }
        }
        Err(())
    }

    fn wait_idle(&mut self) -> Result<(), ()> {
        let start = self.regs.now_us();
        for _ in 0..POLLS {
            if self.regs.read32(CMD) & START == 0 && self.regs.read32(STATUS) & BUSY == 0 {
                return Ok(());
            }
            if self.regs.now_us().wrapping_sub(start) >= DATA_US {
                break;
            }
        }
        Err(())
    }

    fn read_data(&mut self, out: &mut [u8; 512]) -> Result<(), ()> {
        let start = self.regs.now_us();
        let mut words = 0;
        for _ in 0..POLLS {
            let raw = self.regs.read32(RINTSTS);
            if raw & FAULTS != 0 {
                return Err(());
            }
            let status = self.regs.read32(STATUS);
            if status & EMPTY == 0 {
                // As on SDMMC0, STATUS[29:17] counts occupied FIFO words.
                // A nonempty sample is sufficient for at least one word.
                let count = ((status >> 17) & 0x1fff).clamp(1, 32) as usize;
                if count > 128 - words {
                    return Err(());
                }
                for dst in out[words * 4..(words + count) * 4].chunks_exact_mut(4) {
                    dst.copy_from_slice(&self.regs.read32(FIFO).to_le_bytes());
                }
                words += count;
            } else if raw & TRANSFER != 0 && status & BUSY == 0 {
                if words != 128 || self.regs.read32(RINTSTS) & FAULTS != 0 {
                    return Err(());
                }
                self.regs.write32(RINTSTS, TRANSFER);
                return Ok(());
            }
            if self.regs.now_us().wrapping_sub(start) >= DATA_US {
                break;
            }
        }
        Err(())
    }

    fn write_data(&mut self, data: &[u8; 512]) -> Result<(), ()> {
        let start = self.regs.now_us();
        let mut words = 0;
        for _ in 0..POLLS {
            let raw = self.regs.read32(RINTSTS);
            if raw & FAULTS != 0 {
                return Err(());
            }
            let status = self.regs.read32(STATUS);
            if words < 128 {
                if raw & TRANSFER != 0 {
                    return Err(());
                }
                if status & FULL == 0 {
                    self.regs.write32(
                        FIFO,
                        u32::from_le_bytes(
                            data[words * 4..words * 4 + 4].try_into().map_err(|_| ())?,
                        ),
                    );
                    words += 1;
                }
            } else if raw & TRANSFER != 0 && status & BUSY == 0 {
                self.regs.write32(RINTSTS, TRANSFER);
                return Ok(());
            }
            let limit = if words == 128 { PROGRAM_US } else { DATA_US };
            if self.regs.now_us().wrapping_sub(start) >= limit {
                break;
            }
        }
        Err(())
    }
}

fn response_error(index: u32, arg: u32, data: bool, result: u32) -> bool {
    match index {
        0 | 1 | 2 | 9 | 41 => false,
        3 if arg == 0 => false, // R6 is checked by assigned_rca.
        // SD SEND_IF_COND returns R7. MMC SEND_EXT_CSD uses the same
        // index with a data phase and must retain the R1 error checks.
        8 if !data => result != 0x1aa,
        _ => result & 0xfff9_a088 != 0,
    }
}

fn assigned_rca(r6: u32) -> Option<u32> {
    let address = r6 & 0xffff_0000;
    (address != 0 && r6 & 0xe000 == 0).then_some(address)
}

fn valid_mbr(b: &[u8; 512]) -> bool {
    b[510..] == [0x55, 0xaa]
        && b[446] == 0
        && b[450] == 0x0c
        && b[454..458] == 64u32.to_le_bytes()
        && b[458..462] == (USER_END - USER_START).to_le_bytes()
        && b[462..510] == [0; 48]
}

fn valid_boot(b: &[u8; 512]) -> bool {
    b[510..] == [0x55, 0xaa]
        && b[11..17] == [0, 2, 1, 64, 1, 2]
        && b[28..32] == 64u32.to_le_bytes()
        && b[32..36] == (USER_END - USER_START).to_le_bytes()
        && b[36..40] == 3936u32.to_le_bytes()
        && b[44..48] == 2u32.to_le_bytes()
        && b[50..52] == [6, 0]
        && &b[82..90] == b"FAT32   "
}

#[cfg(test)]
mod tests {
    use super::*;
    fn boot_fixture() -> [u8; 512] {
        let mut boot = [0u8; 512];
        boot[11..17].copy_from_slice(&[0, 2, 1, 64, 1, 2]);
        boot[28] = 64;
        boot[32..36].copy_from_slice(&511936u32.to_le_bytes());
        boot[36..40].copy_from_slice(&3936u32.to_le_bytes());
        boot[44] = 2;
        boot[50] = 6;
        boot[82..90].copy_from_slice(b"FAT32   ");
        boot[510..].copy_from_slice(&[0x55, 0xaa]);
        boot
    }
    #[test]
    fn file_clock_requires_divider_and_both_boot_copies() {
        struct Clock {
            divider: u32,
            ignore: bool,
            bad: u32,
            lba: u32,
            words: usize,
            reads: u32,
            boot: [u8; 512],
        }
        impl Registers for Clock {
            fn now_us(&mut self) -> u32 {
                0
            }
            fn write32(&mut self, reg: u32, v: u32) {
                match reg {
                    r if r == BASE + 8 && !self.ignore => self.divider = v,
                    CMDARG => self.lba = v / 512,
                    CMD if v & 63 == 17 => {
                        assert_eq!(self.lba, USER_START + self.reads * 6);
                        self.reads += 1;
                        self.words = 0;
                    }
                    _ => (),
                }
            }
            fn read32(&mut self, reg: u32) -> u32 {
                match reg {
                    r if r == BASE + 8 => self.divider,
                    RINTSTS => DONE | if self.words == 128 { TRANSFER } else { 0 },
                    STATUS => {
                        if self.words == 128 {
                            EMPTY
                        } else {
                            32 << 17
                        }
                    }
                    FIFO => {
                        let i = self.words * 4;
                        self.words += 1;
                        if self.bad == self.reads {
                            0
                        } else {
                            u32::from_le_bytes(self.boot[i..i + 4].try_into().unwrap())
                        }
                    }
                    _ => 0,
                }
            }
        }
        for (ignore, bad, reads, ok) in [
            (true, 0, 0, false),
            (false, 1, 1, false),
            (false, 2, 2, false),
            (false, 0, 2, true),
        ] {
            let regs = Clock {
                divider: 1,
                ignore,
                bad,
                lba: 0,
                words: 128,
                reads: 0,
                boot: boot_fixture(),
            };
            let mut dev = Emmc {
                regs,
                sectors: USER_END,
                rca: RCA,
                byte_addressed: true,
                partition: USER_START,
                active: false,
            };
            assert_eq!(dev.enable_file_clock(&mut [0; 512]).is_some(), ok);
            assert_eq!(dev.regs.reads, reads);
        }
    }
    struct Fake {
        writes: usize,
    }
    impl Registers for Fake {
        fn read32(&mut self, _: u32) -> u32 {
            0
        }
        fn write32(&mut self, _: u32, _: u32) {
            self.writes += 1;
        }
        fn now_us(&mut self) -> u32 {
            0
        }
    }
    #[test]
    fn internal_write_waits_for_programming_but_never_replays_a_write() {
        struct Chip {
            now: u32,
            writes: u32,
            queries: u32,
            response: u32,
            first: u32,
        }
        impl Registers for Chip {
            fn read32(&mut self, address: u32) -> u32 {
                match address {
                    CMD => 0,
                    STATUS if self.writes == 128 && self.now < 180_000 => BUSY,
                    STATUS => 0,
                    RINTSTS => DONE | if self.writes == 128 { TRANSFER } else { 0 },
                    RESP0 => match self.queries {
                        0 => 0x900,
                        1 => self.first,
                        _ => self.response,
                    },
                    _ => panic!(),
                }
            }
            fn write32(&mut self, address: u32, value: u32) {
                match address {
                    FIFO => self.writes += 1,
                    CMD if value & 63 == 13 => self.queries += 1,
                    CMD => {
                        assert_eq!(value & 63, 24);
                        assert_eq!(self.writes, 0);
                    }
                    _ => (),
                }
            }
            fn now_us(&mut self) -> u32 {
                self.now += 500;
                self.now
            }
        }
        for (first, response, ready) in [
            (0xe00, 0x900, true),
            (0x800, 0x900, true),
            (0xe00, 0xe00, false),
            (0x400, 0x900, false),
            (0x80000900, 0x900, false),
        ] {
            let mut device = Emmc {
                regs: Chip {
                    now: 0,
                    writes: 0,
                    queries: 0,
                    response,
                    first,
                },
                sectors: USER_END,
                rca: RCA,
                byte_addressed: true,
                partition: USER_START,
                active: true,
            };
            assert_eq!(device.write(USER_START, &[0; 512]), ready);
            assert_eq!(device.regs.writes, 128);
            assert!(device.regs.now < 700_000);
        }
    }
    #[test]
    fn fifo_bursts_require_one_complete_sector_and_clean_completion() {
        struct Source {
            total: u32,
            read: u32,
            polls: u32,
            fault: bool,
        }
        impl Registers for Source {
            fn read32(&mut self, address: u32) -> u32 {
                match address {
                    STATUS => {
                        self.polls += 1;
                        if self.read == self.total {
                            EMPTY
                        } else {
                            (self.total - self.read).min(32) << 17
                        }
                    }
                    RINTSTS if self.read == self.total => {
                        TRANSFER | if self.fault { 1 << 7 } else { 0 }
                    }
                    RINTSTS => 0,
                    FIFO => {
                        assert!(self.read < self.total);
                        self.read += 1;
                        self.read
                    }
                    _ => panic!(),
                }
            }
            fn write32(&mut self, address: u32, value: u32) {
                assert_eq!((address, value), (RINTSTS, TRANSFER));
            }
            fn now_us(&mut self) -> u32 {
                0
            }
        }
        for (total, fault) in [(128, false), (127, false), (129, false), (128, true)] {
            let mut device = Emmc {
                regs: Source {
                    total,
                    read: 0,
                    polls: 0,
                    fault,
                },
                sectors: USER_END,
                rca: RCA,
                byte_addressed: true,
                partition: USER_START,
                active: true,
            };
            let mut buf = [0; 512];
            let valid = device.read_data(&mut buf).is_ok();
            assert_eq!(valid, total == 128 && !fault);
            if valid {
                assert_eq!(device.regs.polls, 5);
                for (i, word) in buf.chunks_exact(4).enumerate() {
                    assert_eq!(word, (i as u32 + 1).to_le_bytes());
                }
            }
        }
    }
    #[test]
    fn partition_validation_rejects_redirects_and_other_geometries() {
        let mut mbr = [0u8; 512];
        mbr[510..].copy_from_slice(&[0x55, 0xaa]);
        mbr[450] = 12;
        mbr[454] = 64;
        mbr[458..462].copy_from_slice(&511936u32.to_le_bytes());
        assert!(valid_mbr(&mbr));
        for i in [446, 450, 454, 457, 458, 461, 462, 509, 510, 511] {
            let mut bad = mbr;
            bad[i] ^= 1;
            assert!(!valid_mbr(&bad));
        }
        let boot = boot_fixture();
        assert!(valid_boot(&boot));
        for i in [
            11, 12, 13, 14, 15, 16, 28, 31, 32, 35, 36, 39, 44, 50, 82, 510,
        ] {
            let mut bad = boot;
            bad[i] ^= 1;
            assert!(!valid_boot(&bad));
        }
    }

    #[test]
    #[ignore = "requires a private double-read Nano user disk image"]
    fn inspect_user_backup() {
        extern crate std;
        use crate::fat::{BlockDevice, OwnedFat32};
        use std::{
            fs::File,
            io::{Read, Seek, SeekFrom},
        };
        struct Partition(File);
        impl BlockDevice for Partition {
            type Error = std::io::Error;
            fn sectors(&self) -> u64 {
                u64::from(USER_END - USER_START)
            }
            fn read_sector(&mut self, lba: u64, out: &mut [u8; 512]) -> Result<(), Self::Error> {
                assert!(lba < self.sectors());
                self.0.seek(SeekFrom::Start((64 + lba) * 512))?;
                self.0.read_exact(out)
            }
        }
        let mut disk =
            Partition(File::open(std::env::var_os("OPENDAC_USER_IMAGE").unwrap()).unwrap());
        let mut sector = [0; 512];
        disk.0.read_exact(&mut sector).unwrap();
        assert!(valid_mbr(&sector));
        for lba in [0, 6] {
            disk.read_sector(lba, &mut sector).unwrap();
            assert!(valid_boot(&sector));
        }
        let mut volume = OwnedFat32::mount(disk).unwrap();
        let mut root = volume.read_dir("/").unwrap();
        let mut entries = 0;
        while root.next_entry().unwrap().is_some() {
            entries += 1;
        }
        std::println!("Read {entries} root entries");
    }

    #[test]
    fn cmd8_validates_sd_echo_and_mmc_status_separately() {
        assert!(!response_error(8, 0x1aa, false, 0x1aa));
        assert!(response_error(8, 0x1aa, false, 0x1ab));
        assert!(response_error(8, 0, true, 0x1aa));
        assert!(!response_error(8, 0, true, 0x900));
        assert!(response_error(24, 0, true, 0x8000_0000));
    }

    #[test]
    fn sd_assigned_address_checks_r6_before_selection() {
        assert_eq!(assigned_rca(0xabcd_0500), Some(0xabcd_0000));
        assert_eq!(assigned_rca(0x0500), None);
        assert_eq!(assigned_rca(0xabcd_2500), None);
    }

    #[test]
    fn unpowered_open_does_not_issue_commands() {
        assert!(Emmc::open(Fake { writes: 0 }).is_none());
    }
    #[test]
    fn physical_window_is_enforced_before_any_io() {
        let mut dev = Emmc {
            regs: Fake { writes: 0 },
            sectors: USER_END,
            rca: RCA,
            byte_addressed: false,
            partition: USER_START,
            active: true,
        };
        let mut out = [0; 512];
        for sector in [0, USER_START - 1, USER_END, u32::MAX] {
            assert!(!dev.read(sector, &mut out));
            assert!(!dev.write(sector, &out));
        }
        assert_eq!(dev.regs.writes, 0);
        assert!(dev.allowed(USER_START));
        assert!(dev.allowed(USER_END - 1));
        dev.partition = USER_START - LOADER_OFFSET;
        assert!(!dev.allowed(dev.partition - 1));
        assert!(dev.allowed(dev.partition));
        assert!(dev.allowed(dev.partition + PARTITION_LEN - 1));
        assert!(!dev.allowed(dev.partition + PARTITION_LEN));
        dev.partition = 0;
        assert!(!dev.allowed(0));
        dev.partition = USER_START;
        dev.sectors = USER_START;
        assert!(!dev.write(USER_START, &out));
        assert_eq!(dev.regs.writes, 0);
    }
}
