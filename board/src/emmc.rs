//! SDMMC1 on the Nano. Normal I/O is limited to the validated FAT32 partition.
//! Controller setup follows RKNanoD TRM chapters 3, 4 and 11.

use crate::sd::Registers;

#[cfg(any(test, feature = "split-player", opendac_experimental_app_slot))]
pub mod app_slot;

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

/// Timing buckets. Ready is inclusive of its command and idle waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Command,
    Fifo,
    Stop,
    Busy,
    Ready,
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    Timeout,
    Interrupt,
    Response,
    Length,
    State,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timing {
    pub count: u32,
    pub total_us: u32,
    pub max_us: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommandTrace {
    pub argument: u32,
    pub index: u8,
    pub blocks: u8,
    pub fifo_words: u16,
    pub issued: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub trace: CommandTrace,
    pub raw_interrupt: u32,
    pub status: u32,
    pub response: u32,
    pub phase: Phase,
    pub kind: FailureKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Diagnostics {
    timings: [Timing; 6],
    pub last: CommandTrace,
    pub first_failure: Option<Failure>,
}

impl Diagnostics {
    pub fn timings(&self) -> &[Timing; 6] {
        &self.timings
    }

    pub fn timing(&self, phase: Phase) -> Timing {
        self.timings
            .get(phase as usize)
            .copied()
            .unwrap_or_default()
    }
}

/// Controller-1 session with a verified user-area geometry.
/// The caller must serialize all access to SDMMC1 and retain its power and mux.
pub struct Emmc<R> {
    regs: R,
    sectors: u32,
    rca: u32,
    byte_addressed: bool,
    partition: u32,
    active: bool,
    diagnostics: Option<Diagnostics>,
}

impl<R: Registers> Emmc<R> {
    /// Volatile snapshot for this File open, including identification.
    pub fn diagnostics(&self) -> Option<Diagnostics> {
        self.diagnostics
    }

    #[inline(never)]
    fn time(&mut self, phase: Phase, start: u32) {
        if self.diagnostics.is_some() {
            let elapsed = self.regs.now_us().wrapping_sub(start);
            self.record_time(phase, elapsed);
        }
    }

    fn record_time(&mut self, phase: Phase, elapsed: u32) {
        if let Some(diag) = &mut self.diagnostics {
            let timing = &mut diag.timings[phase as usize];
            timing.count = timing.count.saturating_add(1);
            timing.total_us = timing.total_us.saturating_add(elapsed);
            timing.max_us = timing.max_us.max(elapsed);
        }
    }

    #[inline(never)]
    fn fail(&mut self, phase: Phase, kind: FailureKind) {
        if let Some(diag) = &mut self.diagnostics
            && diag.first_failure.is_none()
        {
            diag.first_failure = Some(Failure {
                trace: diag.last,
                raw_interrupt: self.regs.read32(RINTSTS),
                status: self.regs.read32(STATUS),
                response: self.regs.read32(RESP0),
                phase,
                kind,
            });
        }
    }

    #[allow(dead_code)]
    fn trace_command(&mut self, index: u32, argument: u32, blocks: u8) {
        if let Some(diag) = &mut self.diagnostics {
            diag.last = CommandTrace {
                index: index as u8,
                argument,
                blocks,
                ..CommandTrace::default()
            };
        }
    }

    fn fifo_progress(&mut self, words: usize) {
        if let Some(diag) = &mut self.diagnostics {
            diag.last.fifo_words = words as u16;
        }
    }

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
        regs.write32(CRU + 0xc4, 0x0002_0000);
        Self::open_checked(regs, metrics, file).ok()
    }

    /// Called only with both storage sessions idle. Preserve retirement
    /// status on failed identification so LiveTools can quarantine the bus.
    #[cfg(feature = "split-player")]
    pub fn open_tools(mut regs: R) -> Result<Self, bool> {
        regs.write32(CRU + 0xc4, 0x0002_0000);
        Self::open_checked(regs, &mut [0; 4], false)
    }

    /// SDMMC0 already owns the shared reset. Touch only SDMMC1's clock,
    /// pins and local controller registers until this session is retired.
    /// An error carries whether controller retirement was verified.
    pub fn open_independent(mut regs: R) -> Result<Self, bool> {
        if regs.read32(CRU + 0xc4) & 2 != 0 {
            return Err(true);
        }
        Self::open_checked(regs, &mut [0; 4], false)
    }

    fn open_checked(mut regs: R, metrics: &mut [u32; 4], file: bool) -> Result<Self, bool> {
        *metrics = [0x100, 0, 0, 0];
        if !Self::present(&mut regs) {
            return Err(true);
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
            diagnostics: file.then(Diagnostics::default),
        };
        if this.identify(metrics, file).is_none() {
            metrics[2] = this.regs.read32(RINTSTS);
            metrics[3] = this.regs.read32(STATUS);
            return Err(this.abandon());
        }
        Ok(this)
    }

    // Local reset only. Neither this nor ordinary release asserts the
    // shared reset. Failure requires preserving both controller owners.
    fn abandon(&mut self) -> bool {
        self.active = false;
        self.regs.write32(BASE + 0x24, 0);
        self.regs.write32(CTRL, 7);
        if self.clear(CTRL, 7).is_none() {
            return false;
        }
        self.regs.write32(CRU + 0x84, 0x0200_0200);
        self.regs.read32(CRU + 0x84) & 0x200 != 0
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

    #[inline(never)]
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

    /// Read up to eight consecutive physical sectors. Discard all output on failure.
    pub fn read_batch(&mut self, start: u32, out: &mut [[u8; 512]]) -> bool {
        if let [sector] = out {
            return self.read(start, sector);
        }
        batch::transfer(self, start, out.len(), 8, false, |dev| {
            let mut words = 0;
            let result = dev.read_batch_data(out.as_flattened_mut(), &mut words);
            dev.fifo_progress(words);
            result
        })
    }

    fn read_batch_data(&mut self, out: &mut [u8], words: &mut usize) -> Result<(), FailureKind> {
        let start = self.regs.now_us();
        for _ in 0..POLLS {
            let raw = self.regs.read32(RINTSTS);
            if raw & FAULTS != 0 {
                return Err(FailureKind::Interrupt);
            }
            let status = self.regs.read32(STATUS);
            if status & EMPTY == 0 {
                let count = ((status >> 17) & 0x1fff).clamp(1, 32) as usize;
                if count > out.len() / 4 - *words {
                    return Err(FailureKind::Length);
                }
                for dst in out[*words * 4..(*words + count) * 4].chunks_exact_mut(4) {
                    dst.copy_from_slice(&self.regs.read32(FIFO).to_le_bytes());
                }
                *words += count;
            } else if raw & TRANSFER != 0 {
                if *words != out.len() / 4 {
                    return Err(FailureKind::Length);
                }
                return if self.regs.read32(RINTSTS) & FAULTS == 0 {
                    Ok(())
                } else {
                    Err(FailureKind::Interrupt)
                };
            }
            if self.regs.now_us().wrapping_sub(start) >= DATA_US {
                break;
            }
        }
        Err(FailureKind::Timeout)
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

    /// Write one or two consecutive sectors. Failure may have committed a prefix.
    pub fn write_batch(&mut self, start: u32, data: &[[u8; 512]]) -> bool {
        if let [sector] = data {
            return self.write(start, sector);
        }
        batch::transfer(self, start, data.len(), 2, true, |dev| {
            let mut words = 0;
            let result = dev.write_batch_data(data.as_flattened(), &mut words);
            dev.fifo_progress(words);
            result
        })
    }

    fn write_batch_data(&mut self, data: &[u8], words: &mut usize) -> Result<(), FailureKind> {
        let start = self.regs.now_us();
        let expected = data.len() / 4;
        for _ in 0..POLLS {
            let raw = self.regs.read32(RINTSTS);
            if raw & FAULTS != 0 {
                return Err(FailureKind::Interrupt);
            }
            if raw & TRANSFER != 0 {
                if *words != expected {
                    return Err(FailureKind::Length);
                }
                return if self.regs.read32(RINTSTS) & FAULTS == 0 {
                    Ok(())
                } else {
                    Err(FailureKind::Interrupt)
                };
            }
            if *words < expected && self.regs.read32(STATUS) & FULL == 0 {
                let offset = *words * 4;
                let word = u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
                self.regs.write32(FIFO, word);
                *words += 1;
            }
            if self.regs.now_us().wrapping_sub(start) >= DATA_US {
                break;
            }
        }
        Err(FailureKind::Timeout)
    }

    fn program_complete(&mut self) -> bool {
        let start = self.regs.now_us();
        let result = self.ready(start);
        self.time(Phase::Ready, start);
        result
    }

    fn ready(&mut self, start: u32) -> bool {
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
                _ => {
                    self.fail(Phase::Ready, FailureKind::State);
                    return false;
                }
            }
        }
        self.fail(Phase::Ready, FailureKind::Timeout);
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
        let stopped = self.clear(CMD, START).is_some() && self.regs.read32(RINTSTS) & FAULTS == 0;
        if !stopped {
            self.fail(Phase::Release, FailureKind::State);
        }
        stopped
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
                // All earlier identification failures abort the open.
                if let Some(diag) = &mut self.diagnostics {
                    diag.first_failure = None;
                }
                Some(None)
            }
            Err(()) => None,
        }
    }

    #[inline(never)]
    fn command(&mut self, index: u32, arg: u32, data: bool, write: bool) -> Result<u32, ()> {
        if let Some(diag) = &mut self.diagnostics {
            diag.last = CommandTrace {
                index: index as u8,
                argument: arg,
                blocks: u8::from(data),
                ..CommandTrace::default()
            };
        }
        self.wait_idle()?;
        if self.regs.read32(RINTSTS) & FAULTS != 0 {
            self.fail(Phase::Command, FailureKind::Interrupt);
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
        if let Some(diag) = &mut self.diagnostics {
            diag.last.issued = true;
        }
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
        let result = self.command_response(index, arg, data, start);
        if let Err(kind) = result {
            self.fail(Phase::Command, kind);
        }
        if matches!(result, Ok(_) | Err(FailureKind::Response)) {
            self.regs.write32(RINTSTS, DONE);
        }
        self.time(Phase::Command, start);
        result.map_err(|_| ())
    }

    fn command_response(
        &mut self,
        index: u32,
        arg: u32,
        data: bool,
        start: u32,
    ) -> Result<u32, FailureKind> {
        for _ in 0..POLLS {
            let cmd = self.regs.read32(CMD);
            let raw = self.regs.read32(RINTSTS);
            if raw & FAULTS != 0 {
                return Err(FailureKind::Interrupt);
            }
            if cmd & START == 0 && raw & DONE != 0 {
                let result = self.regs.read32(RESP0);
                if response_error(index, arg, data, result) {
                    return Err(FailureKind::Response);
                }
                return Ok(result);
            }
            if self.regs.now_us().wrapping_sub(start) >= COMMAND_US {
                break;
            }
        }
        Err(FailureKind::Timeout)
    }

    fn wait_idle(&mut self) -> Result<(), ()> {
        let start = self.regs.now_us();
        for _ in 0..POLLS {
            if self.regs.read32(CMD) & START == 0 && self.regs.read32(STATUS) & BUSY == 0 {
                self.time(Phase::Busy, start);
                return Ok(());
            }
            if self.regs.now_us().wrapping_sub(start) >= DATA_US {
                break;
            }
        }
        self.time(Phase::Busy, start);
        self.fail(Phase::Busy, FailureKind::Timeout);
        Err(())
    }

    fn read_data(&mut self, out: &mut [u8; 512]) -> Result<(), ()> {
        let start = self.regs.now_us();
        let mut words = 0;
        let mut result = Err(FailureKind::Timeout);
        for _ in 0..POLLS {
            let raw = self.regs.read32(RINTSTS);
            if raw & FAULTS != 0 {
                result = Err(FailureKind::Interrupt);
                break;
            }
            let status = self.regs.read32(STATUS);
            if status & EMPTY == 0 {
                // As on SDMMC0, STATUS[29:17] counts occupied FIFO words.
                // A nonempty sample is sufficient for at least one word.
                let count = ((status >> 17) & 0x1fff).clamp(1, 32) as usize;
                if count > 128 - words {
                    result = Err(FailureKind::Length);
                    break;
                }
                for dst in out[words * 4..(words + count) * 4].chunks_exact_mut(4) {
                    dst.copy_from_slice(&self.regs.read32(FIFO).to_le_bytes());
                }
                words += count;
            } else if raw & TRANSFER != 0 && status & BUSY == 0 {
                result = if words != 128 {
                    Err(FailureKind::Length)
                } else if self.regs.read32(RINTSTS) & FAULTS != 0 {
                    Err(FailureKind::Interrupt)
                } else {
                    self.regs.write32(RINTSTS, TRANSFER);
                    Ok(())
                };
                break;
            }
            if self.regs.now_us().wrapping_sub(start) >= DATA_US {
                break;
            }
        }
        self.finish_data(start, start, words, result)
    }

    fn write_data(&mut self, data: &[u8; 512]) -> Result<(), ()> {
        let start = self.regs.now_us();
        let mut words = 0;
        let mut busy_at = start;
        let mut result = Err(FailureKind::Timeout);
        for _ in 0..POLLS {
            let raw = self.regs.read32(RINTSTS);
            if raw & FAULTS != 0 {
                result = Err(FailureKind::Interrupt);
                break;
            }
            let status = self.regs.read32(STATUS);
            if words < 128 {
                if raw & TRANSFER != 0 {
                    result = Err(FailureKind::Length);
                    break;
                }
                if status & FULL == 0 {
                    self.regs.write32(
                        FIFO,
                        u32::from_le_bytes(data[words * 4..words * 4 + 4].try_into().unwrap()),
                    );
                    words += 1;
                }
            } else if raw & TRANSFER != 0 {
                if status & BUSY != 0 {
                    if busy_at == start && self.diagnostics.is_some() {
                        busy_at = self.regs.now_us();
                    }
                } else {
                    self.regs.write32(RINTSTS, TRANSFER);
                    result = Ok(());
                    break;
                }
            }
            let limit = if words == 128 { PROGRAM_US } else { DATA_US };
            if self.regs.now_us().wrapping_sub(start) >= limit {
                break;
            }
        }
        self.finish_data(start, busy_at, words, result)
    }

    #[inline(never)]
    fn finish_data(
        &mut self,
        start: u32,
        busy_at: u32,
        words: usize,
        result: Result<(), FailureKind>,
    ) -> Result<(), ()> {
        self.fifo_progress(words);
        let phase = if busy_at == start {
            self.time(Phase::Fifo, start);
            Phase::Fifo
        } else {
            self.record_time(Phase::Fifo, busy_at.wrapping_sub(start));
            self.time(Phase::Busy, busy_at);
            Phase::Busy
        };
        result.map_err(|kind| self.fail(phase, kind))
    }
}

// Shared by the independently selectable batch entry points.
#[allow(dead_code)]
mod batch {
    use super::*;

    const STOP_ABORT: u32 = 1 << 14;
    const WAIT_PREVIOUS: u32 = 1 << 13;

    #[derive(PartialEq, Eq)]
    enum IssueError {
        BeforeStart,
        AfterStart,
    }

    struct Wait {
        start: u32,
        limit: u32,
        polls: usize,
    }

    impl Wait {
        fn new<R: Registers>(regs: &mut R, limit: u32) -> Self {
            Self {
                start: regs.now_us(),
                limit,
                polls: POLLS,
            }
        }

        fn poll<R: Registers>(&mut self, regs: &mut R) -> bool {
            let available = self.polls != 0 && regs.now_us().wrapping_sub(self.start) < self.limit;
            self.polls = self.polls.saturating_sub(1);
            available
        }
    }

    /// A failure after submission may leave the card in its data state.
    /// Preserve the original fault before the STOP path acknowledges flags.
    pub(super) fn transfer<R: Registers>(
        dev: &mut Emmc<R>,
        start: u32,
        blocks: usize,
        cap: usize,
        write: bool,
        data: impl FnOnce(&mut Emmc<R>) -> Result<(), FailureKind>,
    ) -> bool {
        if !(2..=cap).contains(&blocks) {
            return false;
        }
        let Some(end) = start.checked_add(blocks as u32 - 1) else {
            return false;
        };
        if !dev.allowed(start) || !dev.allowed(end) {
            return false;
        }
        let index = if write { 25 } else { 18 };
        let arg = dev.address(start);
        dev.trace_command(index, arg, blocks as u8);
        if dev.wait_idle().is_err() {
            dev.sectors = 0;
            return false;
        }
        if dev.regs.read32(RINTSTS) & FAULTS != 0 {
            dev.fail(Phase::Command, FailureKind::Interrupt);
            dev.sectors = 0;
            return false;
        }
        dev.regs.write32(BLKSIZ, 512);
        dev.regs.write32(BYTCNT, blocks as u32 * 512);
        let mut wait = Wait::new(&mut dev.regs, COMMAND_US);
        let accepted = issue(
            dev,
            index,
            arg,
            if write { 3 << 9 } else { 1 << 9 },
            &mut wait,
        );
        if accepted == Err(IssueError::BeforeStart) {
            dev.sectors = 0;
            return false;
        }
        let mut complete = false;
        if accepted.is_ok() {
            let at = dev.regs.now_us();
            let result = data(dev);
            dev.time(Phase::Fifo, at);
            if let Err(kind) = result {
                dev.fail(Phase::Fifo, kind);
            }
            complete = result.is_ok();
        }
        let stopped = stop(dev);
        let ready = stopped && finish(dev, write);
        if !(complete && ready) {
            // Preserve geometry and allow clock shutdown through release().
            // The capacity check rejects all further I/O until a fresh open.
            dev.sectors = 0;
            return false;
        }
        true
    }

    fn stop<R: Registers>(dev: &mut Emmc<R>) -> bool {
        let at = dev.regs.now_us();
        dev.trace_command(12, 0, 0);
        let stopped = if dev.clear(CMD, START).is_some() {
            let mut wait = Wait::new(&mut dev.regs, COMMAND_US);
            issue(dev, 12, 0, 0, &mut wait).is_ok()
        } else {
            dev.fail(Phase::Stop, FailureKind::Timeout);
            false
        };
        dev.time(Phase::Stop, at);
        stopped
    }

    fn finish<R: Registers>(dev: &mut Emmc<R>, write: bool) -> bool {
        let mut wait = Wait::new(&mut dev.regs, if write { PROGRAM_US } else { DATA_US });
        let ok = idle(dev, &mut wait);
        if !write || !ok {
            return ok;
        }
        let at = dev.regs.now_us();
        let ready = ready(dev, &mut wait);
        dev.time(Phase::Ready, at);
        ready
    }

    fn idle<R: Registers>(dev: &mut Emmc<R>, wait: &mut Wait) -> bool {
        let at = dev.regs.now_us();
        let failure = loop {
            if !wait.poll(&mut dev.regs) {
                break FailureKind::Timeout;
            }
            if dev.regs.read32(RINTSTS) & FAULTS != 0 {
                break FailureKind::Interrupt;
            }
            if dev.regs.read32(CMD) & START == 0 && dev.regs.read32(STATUS) & BUSY == 0 {
                dev.time(Phase::Busy, at);
                return true;
            }
        };
        dev.fail(Phase::Busy, failure);
        dev.time(Phase::Busy, at);
        false
    }

    fn ready<R: Registers>(dev: &mut Emmc<R>, wait: &mut Wait) -> bool {
        let rca = dev.rca;
        while wait.poll(&mut dev.regs) {
            dev.trace_command(13, rca, 0);
            if !idle(dev, wait) {
                return false;
            }
            let Ok(status) = issue(dev, 13, rca, 0, wait) else {
                return false;
            };
            match status & 0x1f00 {
                0x900 => return true,
                0xe00 | 0x800 => continue,
                _ => {
                    dev.fail(Phase::Ready, FailureKind::State);
                    return false;
                }
            }
        }
        dev.fail(Phase::Ready, FailureKind::Timeout);
        false
    }

    fn issue<R: Registers>(
        dev: &mut Emmc<R>,
        index: u32,
        arg: u32,
        mode: u32,
        wait: &mut Wait,
    ) -> Result<u32, IssueError> {
        let phase = if index == 12 {
            Phase::Stop
        } else {
            Phase::Command
        };
        let at = dev.regs.now_us();
        if !wait.poll(&mut dev.regs) {
            dev.fail(phase, FailureKind::Timeout);
            return Err(IssueError::BeforeStart);
        }
        if index != 12 && dev.regs.read32(RINTSTS) & FAULTS != 0 {
            dev.fail(phase, FailureKind::Interrupt);
            return Err(IssueError::BeforeStart);
        }
        // In particular, clear a prior data fault before STOP_ABORT.
        // STOP ignores the previous-data wait, but START must be clear.
        let stale = DONE | TRANSFER | if index == 12 { FAULTS } else { 0 };
        dev.regs.write32(RINTSTS, stale);
        dev.regs.write32(CMDARG, arg);
        if let Some(diag) = &mut dev.diagnostics {
            diag.last.issued = true;
        }
        let flags = if index == 12 {
            STOP_ABORT
        } else {
            WAIT_PREVIOUS
        };
        dev.regs.write32(CMD, 0xa000_0140 | flags | mode | index);
        let result = loop {
            if !wait.poll(&mut dev.regs) || dev.regs.now_us().wrapping_sub(at) >= COMMAND_US {
                break Err(FailureKind::Timeout);
            }
            let command = dev.regs.read32(CMD);
            let raw = dev.regs.read32(RINTSTS);
            if raw & FAULTS != 0 {
                break Err(FailureKind::Interrupt);
            }
            if command & START == 0 && raw & DONE != 0 {
                let response = dev.regs.read32(RESP0);
                break if dev.regs.read32(RINTSTS) & FAULTS != 0 {
                    Err(FailureKind::Interrupt)
                } else if response_error(index, arg, mode != 0, response) {
                    Err(FailureKind::Response)
                } else {
                    Ok(response)
                };
            }
        };
        if let Err(kind) = result {
            dev.fail(phase, kind);
        }
        if matches!(result, Ok(_) | Err(FailureKind::Response)) {
            dev.regs.write32(RINTSTS, DONE);
        }
        if index != 12 {
            dev.time(phase, at);
        }
        result.map_err(|_| IssueError::AfterStart)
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
                diagnostics: None,
            };
            assert_eq!(dev.enable_file_clock(&mut [0; 512]).is_some(), ok);
            assert_eq!(dev.regs.reads, reads);
        }
    }
    #[test]
    fn diagnostics_capture_timed_out_command_across_wrap_and_preserve_first_failure() {
        struct Chip {
            now: u32,
            status: u32,
        }
        impl Registers for Chip {
            fn read32(&mut self, address: u32) -> u32 {
                match address {
                    STATUS => self.status,
                    RESP0 => 0x900,
                    _ => 0,
                }
            }
            fn write32(&mut self, _: u32, _: u32) {}
            fn now_us(&mut self) -> u32 {
                self.now = self.now.wrapping_add(1_000);
                self.now
            }
        }
        let mut dev = Emmc {
            regs: Chip {
                now: u32::MAX - 7_000,
                status: EMPTY,
            },
            sectors: USER_END,
            rca: RCA,
            byte_addressed: true,
            partition: USER_START,
            active: true,
            diagnostics: Some(Diagnostics::default()),
        };
        assert!(!dev.read(USER_START, &mut [0; 512]));
        let snapshot = dev.diagnostics().unwrap();
        let failure = snapshot.first_failure.unwrap();
        assert_eq!(failure.phase, Phase::Command);
        assert_eq!(failure.kind, FailureKind::Timeout);
        assert_eq!(
            failure.trace,
            CommandTrace {
                argument: USER_START * 512,
                index: 17,
                blocks: 1,
                fifo_words: 0,
                issued: true,
            }
        );
        assert_eq!(failure.status, EMPTY);
        assert_eq!(failure.response, 0x900);
        assert_eq!(
            snapshot.timing(Phase::Command),
            Timing {
                count: 1,
                total_us: 21_000,
                max_us: 21_000,
            }
        );
        dev.regs.status |= BUSY;
        assert!(!dev.write(USER_START, &[0; 512]));
        assert!(!dev.release());
        let snapshot = dev.diagnostics().unwrap();
        assert_eq!(snapshot.first_failure, Some(failure));
        assert_eq!(snapshot.last.index, 24);
        assert!(!snapshot.last.issued);
        assert_eq!(snapshot.timing(Phase::Busy).count, 3);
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
    fn batch_write_requires_stop_and_ready_without_replaying_a_prefix() {
        #[derive(Clone, Copy, Debug)]
        enum Case {
            Single,
            Ready,
            PrefixCrc,
            Early,
            Full,
            StopFault,
            Busy,
            Programming,
            FrozenProgramming,
            SlowStatus,
            NotReady,
            WrongState,
            ResponseError,
        }

        struct Chip {
            case: Case,
            now: u32,
            cmd: u32,
            arg: u32,
            bytes: u32,
            blocks: u32,
            data_commands: u32,
            stops: u32,
            queries: u32,
            fifo_words: u32,
            committed: u32,
            status_at: u32,
            ready_at: u32,
        }

        impl Registers for Chip {
            fn now_us(&mut self) -> u32 {
                if !matches!(self.case, Case::FrozenProgramming) {
                    self.now = self.now.wrapping_add(100);
                }
                self.now
            }

            fn write32(&mut self, address: u32, value: u32) {
                match address {
                    CMDARG => self.arg = value,
                    BLKSIZ => assert_eq!(value, 512),
                    BYTCNT => self.bytes = value,
                    CMD => {
                        self.cmd = value & 63;
                        match self.cmd {
                            24 | 25 => {
                                assert_ne!(value & (1 << 13), 0);
                                assert_eq!(value & (3 << 9), 3 << 9);
                                self.blocks = self.bytes / 512;
                                assert_eq!(
                                    self.arg,
                                    (USER_START + PARTITION_LEN - self.blocks) * 512
                                );
                                self.data_commands += 1;
                            }
                            12 => {
                                assert_eq!(value & (3 << 13), 1 << 14);
                                assert_eq!(self.arg, 0);
                                self.stops += 1;
                                self.ready_at = self.now;
                            }
                            13 => {
                                assert_eq!(self.arg, 0x1234_0000);
                                if !matches!(self.case, Case::Single) {
                                    assert_eq!(self.stops, 1);
                                }
                                self.queries += 1;
                                self.status_at = self.now;
                            }
                            _ => panic!(),
                        }
                    }
                    FIFO => {
                        assert_eq!(
                            value,
                            if self.fifo_words < 128 {
                                0x1111_1111
                            } else {
                                0x2222_2222
                            }
                        );
                        self.fifo_words += 1;
                        self.committed = self.fifo_words / 128;
                    }
                    _ => {}
                }
            }

            fn read32(&mut self, address: u32) -> u32 {
                match address {
                    STATUS if self.cmd == 25 && matches!(self.case, Case::Full) => FULL,
                    STATUS if self.cmd == 25 && self.fifo_words == 256 => BUSY,
                    STATUS if self.cmd == 12 && matches!(self.case, Case::Busy) => BUSY,
                    STATUS
                        if self.cmd == 12
                            && self.now.wrapping_sub(self.ready_at) < 1_000
                            && !matches!(self.case, Case::FrozenProgramming) =>
                    {
                        BUSY
                    }
                    RINTSTS
                        if self.cmd == 25
                            && self.fifo_words == 150
                            && matches!(self.case, Case::PrefixCrc) =>
                    {
                        1 << 7
                    }
                    RINTSTS
                        if self.cmd == 25
                            && self.fifo_words == 128
                            && matches!(self.case, Case::Early) =>
                    {
                        DONE | TRANSFER
                    }
                    RINTSTS if matches!(self.cmd, 24 | 25) && self.fifo_words == self.bytes / 4 => {
                        DONE | TRANSFER
                    }
                    RINTSTS if self.cmd == 12 && matches!(self.case, Case::StopFault) => 1 << 8,
                    RINTSTS
                        if self.cmd == 13
                            && matches!(self.case, Case::SlowStatus)
                            && self.now.wrapping_sub(self.status_at) < 18_000 =>
                    {
                        0
                    }
                    RINTSTS if self.cmd != 0 => DONE,
                    RESP0 if self.cmd == 13 => match self.case {
                        Case::Programming | Case::FrozenProgramming | Case::SlowStatus => 0xe00,
                        Case::NotReady => 0x800,
                        Case::WrongState => 0x400,
                        Case::ResponseError => 0x8000_0900,
                        _ if self.queries == 1 => 0xe00,
                        _ if self.queries == 2 => 0x800,
                        _ => 0x900,
                    },
                    RESP0 => 0x900,
                    _ => 0,
                }
            }
        }

        for (case, words, expected_failure) in [
            (Case::Single, 128, None),
            (Case::Ready, 256, None),
            (
                Case::PrefixCrc,
                150,
                Some((Phase::Fifo, FailureKind::Interrupt)),
            ),
            (Case::Early, 128, Some((Phase::Fifo, FailureKind::Length))),
            (Case::Full, 0, Some((Phase::Fifo, FailureKind::Timeout))),
            (
                Case::StopFault,
                256,
                Some((Phase::Stop, FailureKind::Interrupt)),
            ),
            (Case::Busy, 256, Some((Phase::Busy, FailureKind::Timeout))),
            (
                Case::Programming,
                256,
                Some((Phase::Ready, FailureKind::Timeout)),
            ),
            (
                Case::FrozenProgramming,
                256,
                Some((Phase::Ready, FailureKind::Timeout)),
            ),
            (
                Case::SlowStatus,
                256,
                Some((Phase::Command, FailureKind::Timeout)),
            ),
            (
                Case::NotReady,
                256,
                Some((Phase::Ready, FailureKind::Timeout)),
            ),
            (
                Case::WrongState,
                256,
                Some((Phase::Ready, FailureKind::State)),
            ),
            (
                Case::ResponseError,
                256,
                Some((Phase::Command, FailureKind::Response)),
            ),
        ] {
            let mut dev = Emmc {
                regs: Chip {
                    case,
                    now: u32::MAX - 25_000,
                    cmd: 0,
                    arg: 0,
                    bytes: 0,
                    blocks: 0,
                    data_commands: 0,
                    stops: 0,
                    queries: 0,
                    fifo_words: 0,
                    committed: 0,
                    status_at: 0,
                    ready_at: 0,
                },
                sectors: USER_END,
                rca: 0x1234_0000,
                byte_addressed: true,
                partition: USER_START,
                active: true,
                diagnostics: Some(Diagnostics::default()),
            };

            let data = [[0x11; 512], [0x22; 512], [0x33; 512]];
            for (start, count) in [
                (USER_START, 0),
                (USER_START, 3),
                (USER_START - 1, 2),
                (USER_END - 1, 2),
                (u32::MAX, 2),
            ] {
                assert!(!dev.write_batch(start, &data[..count]));
            }
            assert_eq!(dev.regs.cmd, 0);
            let blocks = if matches!(case, Case::Single) { 1 } else { 2 };
            let start = USER_END - blocks as u32;
            assert_eq!(
                dev.write_batch(start, &data[..blocks]),
                expected_failure.is_none(),
                "{case:?}"
            );
            assert_eq!(dev.regs.blocks, blocks as u32);
            assert_eq!(dev.regs.stops, (blocks == 2) as u32);
            assert_eq!(dev.regs.fifo_words, words);
            assert_eq!(dev.regs.committed, words / 128);
            let failure = dev.diagnostics().unwrap().first_failure;
            if matches!(
                case,
                Case::Programming | Case::FrozenProgramming | Case::SlowStatus | Case::NotReady
            ) {
                let timed_out = failure.unwrap();
                assert_eq!(timed_out.kind, FailureKind::Timeout);
                assert_eq!(timed_out.trace.index, 13);
                assert!(matches!(
                    timed_out.phase,
                    Phase::Ready | Phase::Command | Phase::Busy
                ));
                assert!(dev.regs.now.wrapping_sub(dev.regs.ready_at) <= PROGRAM_US + 1_000);
            } else {
                assert_eq!(
                    failure.map(|f| (f.phase, f.kind)),
                    expected_failure,
                    "{case:?}"
                );
            }
            if let Some(failure) = failure {
                if matches!(case, Case::PrefixCrc) {
                    assert_eq!(failure.trace.fifo_words, 150);
                    assert_eq!(failure.raw_interrupt, 1 << 7);
                }
                assert!(!dev.write_batch(start, &data[..blocks]));
                assert!(!dev.write(start, &data[0]));
            }
            assert_eq!(dev.regs.data_commands, 1);
        }
    }

    #[test]
    fn independent_open_never_drives_the_shared_sd_reset() {
        struct Chip {
            in_reset: bool,
        }

        impl Registers for Chip {
            fn read32(&mut self, address: u32) -> u32 {
                match address {
                    a if a == CRU + 0xc4 => u32::from(self.in_reset) << 1,
                    STATUS => 0, // Internal controller absent.
                    _ => panic!("unexpected read {address:#x}"),
                }
            }

            fn write32(&mut self, address: u32, value: u32) {
                assert_eq!((address, value), (CRU + 0x98, 1 << 28));
                assert!(!self.in_reset);
            }

            fn now_us(&mut self) -> u32 {
                unreachable!()
            }
        }

        for in_reset in [false, true] {
            let chip = Chip { in_reset };
            assert!(matches!(Emmc::open_independent(chip), Err(true)));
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
                diagnostics: None,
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
                diagnostics: None,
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
    fn batch_read_protocol_and_fault_cleanup() {
        #[derive(Clone, Copy)]
        enum Fault {
            None,
            Command,
            Data,
            Late,
            Short,
            Excess,
            Empty,
            Stop,
            Busy,
            Start,
        }

        struct Chip {
            now: u32,
            frozen: bool,
            fault: Fault,
            reg_writes: usize,
            cmd: u32,
            arg: u32,
            bytes: usize,
            words: usize,
            commands: [u32; 3],
            count: usize,
            data_irq_reads: usize,
            acknowledged_before_stop: bool,
        }

        impl Registers for Chip {
            fn now_us(&mut self) -> u32 {
                if !self.frozen {
                    self.now = self.now.wrapping_add(25);
                }
                self.now
            }

            fn write32(&mut self, address: u32, value: u32) {
                self.reg_writes += 1;
                match address {
                    CMDARG if self.count == 0 => self.arg = value,
                    BLKSIZ => assert_eq!(value, 512),
                    BYTCNT => self.bytes = value as usize,
                    RINTSTS if self.cmd == 18 && value & FAULTS == FAULTS => {
                        self.acknowledged_before_stop = true;
                    }
                    CMD => {
                        self.cmd = value & 63;
                        self.commands[self.count] = self.cmd;
                        self.count += 1;
                        if self.cmd == 12 {
                            assert_eq!(value & (3 << 13), 1 << 14);
                            assert!(self.acknowledged_before_stop);
                        }
                    }
                    _ => {}
                }
            }

            fn read32(&mut self, address: u32) -> u32 {
                let total = match self.fault {
                    Fault::Short => (self.bytes / 4).saturating_sub(1),
                    Fault::Excess => self.bytes / 4 + 1,
                    Fault::Empty => 0,
                    _ => self.bytes / 4,
                };
                match address {
                    CMD if self.cmd == 18 && matches!(self.fault, Fault::Start) => START,
                    RINTSTS if self.cmd == 18 && matches!(self.fault, Fault::Command) => 1 << 6,
                    RINTSTS if self.cmd == 12 && matches!(self.fault, Fault::Stop) => 1 << 8,
                    RINTSTS
                        if self.cmd == 18
                            && self.words >= 34
                            && matches!(self.fault, Fault::Data) =>
                    {
                        1 << 7
                    }
                    RINTSTS if self.cmd == 12 => DONE,
                    RINTSTS if self.cmd == 17 => {
                        DONE | if self.words == total { TRANSFER } else { 0 }
                    }
                    RINTSTS
                        if self.cmd == 18
                            && self.words == total
                            && !matches!(self.fault, Fault::Empty) =>
                    {
                        self.data_irq_reads += 1;
                        if self.data_irq_reads > 1 && matches!(self.fault, Fault::Late) {
                            TRANSFER | 1 << 7
                        } else {
                            DONE | TRANSFER
                        }
                    }
                    RINTSTS if self.cmd == 18 => DONE,
                    STATUS if matches!(self.cmd, 17 | 18) => {
                        (if self.cmd == 18 { BUSY } else { 0 })
                            | if self.words == total {
                                EMPTY
                            } else {
                                ((total - self.words).min(17) as u32) << 17
                            }
                    }
                    STATUS if self.cmd == 12 && matches!(self.fault, Fault::Busy) => BUSY,
                    STATUS => EMPTY,
                    FIFO => {
                        self.words += 1;
                        self.words as u32
                    }
                    RESP0 => 0x900,
                    _ => 0,
                }
            }
        }

        for (blocks, byte_addressed, fault, failure, commands) in [
            (1, true, Fault::None, None, &[17][..]),
            (2, true, Fault::None, None, &[18, 12][..]),
            (4, false, Fault::None, None, &[18, 12][..]),
            (8, true, Fault::None, None, &[18, 12][..]),
            (
                2,
                true,
                Fault::Command,
                Some((Phase::Command, FailureKind::Interrupt)),
                &[18, 12][..],
            ),
            (
                2,
                true,
                Fault::Data,
                Some((Phase::Fifo, FailureKind::Interrupt)),
                &[18, 12][..],
            ),
            (
                2,
                true,
                Fault::Late,
                Some((Phase::Fifo, FailureKind::Interrupt)),
                &[18, 12][..],
            ),
            (
                2,
                true,
                Fault::Short,
                Some((Phase::Fifo, FailureKind::Length)),
                &[18, 12][..],
            ),
            (
                2,
                true,
                Fault::Excess,
                Some((Phase::Fifo, FailureKind::Length)),
                &[18, 12][..],
            ),
            (
                2,
                true,
                Fault::Empty,
                Some((Phase::Fifo, FailureKind::Timeout)),
                &[18, 12][..],
            ),
            (
                2,
                true,
                Fault::Stop,
                Some((Phase::Stop, FailureKind::Interrupt)),
                &[18, 12][..],
            ),
            (
                2,
                true,
                Fault::Busy,
                Some((Phase::Busy, FailureKind::Timeout)),
                &[18, 12][..],
            ),
            (
                2,
                true,
                Fault::Start,
                Some((Phase::Command, FailureKind::Timeout)),
                &[18][..],
            ),
        ] {
            let chip = Chip {
                now: u32::MAX - 100,
                frozen: matches!(fault, Fault::Start),
                fault,
                reg_writes: 0,
                cmd: 0,
                arg: 0,
                bytes: 0,
                words: 0,
                commands: [0; 3],
                count: 0,
                data_irq_reads: 0,
                acknowledged_before_stop: false,
            };
            let partition = if byte_addressed {
                USER_START - LOADER_OFFSET
            } else {
                USER_START
            };
            let end = partition + PARTITION_LEN;
            let mut dev = Emmc {
                regs: chip,
                sectors: end,
                rca: RCA,
                byte_addressed,
                partition,
                active: true,
                diagnostics: Some(Diagnostics::default()),
            };
            let mut out = [[0; 512]; 9];
            for (start, count) in [
                (partition, 0),
                (partition, 9),
                (partition - 1, 2),
                (end - 1, 2),
                (u32::MAX, 2),
            ] {
                assert!(!dev.read_batch(start, &mut out[..count]));
            }
            assert_eq!(dev.regs.reg_writes, 0);
            let start = end - blocks as u32;
            assert_eq!(dev.read_batch(start, &mut out[..blocks]), failure.is_none());
            assert_eq!(&dev.regs.commands[..dev.regs.count], commands);
            assert_eq!(dev.regs.bytes, blocks * 512);
            assert_eq!(
                dev.regs.arg,
                if byte_addressed { start * 512 } else { start }
            );
            let captured = dev.diagnostics().unwrap().first_failure;
            assert_eq!(captured.map(|f| (f.phase, f.kind)), failure);
            if let Some(captured) = captured {
                if matches!(fault, Fault::Data) {
                    assert_eq!(captured.trace.fifo_words, 34);
                    assert_eq!(captured.raw_interrupt, 1 << 7);
                }
                assert!(!dev.read(partition, &mut out[0]));
                assert_eq!(&dev.regs.commands[..dev.regs.count], commands);
            } else {
                for (i, word) in out[..blocks].as_flattened().chunks_exact(4).enumerate() {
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
            diagnostics: None,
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
