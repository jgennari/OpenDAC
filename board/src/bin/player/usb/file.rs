#[path = "bot.rs"]
mod bot;

use super::*;
use bot::{Action, Command, MEDIUM_ERROR, NO_MEDIUM, Sense};
use opendac::nano_layout::{FILE_BANK_SECTORS, FileBanks};
use storage::Storage;

enum State {
    Command,
    Read(u64),
    Write { sector: usize },
    Data { at: usize, end: usize },
    ShortPacket,
    Status,
    StatusInFlight,
    ResetRequired,
}

pub struct File<'a> {
    pub read_probe: u8,
    pub resets: u32,
    pub profile: [[u32; 3]; 4],
    storage: Storage,
    banks: &'a mut FileBanks,
    bank: usize,
    mps: usize,
    state: State,
    sense: [Sense; 2],
    lun: usize,
    prevent: [bool; 2],
    ejected: [bool; 2],
    offered: [bool; 2],
    eject_in_flight: bool,
    accessed: [bool; 2],
    received: usize,
    pending: Option<Command>,
    tag: [u8; 4],
    residue: u32,
    remaining: u32,
    sent: u32,
    lba: Option<u64>,
    status: u8,
    internal_pending: bool,
}

impl<'a> File<'a> {
    pub fn new(banks: &'a mut FileBanks) -> Self {
        Self {
            read_probe: 0,
            resets: 0,
            profile: [[0; 3]; 4],
            storage: Storage::new(),
            banks,
            bank: 0,
            mps: 64,
            state: State::Command,
            sense: [Sense(0, 0); 2],
            lun: 0,
            prevent: [false; 2],
            ejected: [false; 2],
            offered: [false; 2],
            eject_in_flight: false,
            accessed: [false; 2],
            received: 0,
            pending: None,
            tag: [0; 4],
            residue: 0,
            remaining: 0,
            sent: 0,
            lba: None,
            status: 0,
            internal_pending: false,
        }
    }

    pub fn sd_width(&self) -> u8 {
        self.storage.sd_width()
    }

    pub fn internal_mhz(&mut self) -> u8 {
        self.storage.internal_mhz()
    }

    // Two concurrent FAT scans can exhaust the host activation timeout.
    // Leave the removable LUN visible and report an empty reader until
    // the large card has had one activation window on the wire.
    pub fn begin_mount(&mut self) {
        if self.read_probe == 0x80 {
            self.storage.defer_sd_reset();
        }
        let sd = self.storage.capacity(0).0;
        self.offered = [sd != 0, self.storage.capacity(1).0 != 0];
        self.internal_pending = sd > 64 * 1024 * 1024 * 2 && self.offered[1];
    }

    pub fn advance_mount(&mut self, elapsed_us: u64) {
        self.storage.poll_retired_sd();
        if self.internal_pending && elapsed_us >= 24_000_000 && !self.ejected[0] {
            self.internal_pending = false;
        }
    }

    pub fn present(&self) -> bool {
        self.storage.present()
    }
    #[cfg(not(test))]
    pub fn diagnostics(&self) -> Option<opendac_board::emmc::Diagnostics> {
        self.storage.diagnostics
    }

    pub fn release(&mut self) -> bool {
        self.storage.release()
    }

    pub fn host_owned(&self) -> bool {
        self.accessed.contains(&true)
    }

    /// During SD-loss recovery, only the drained automatic handoff may exit
    /// a live session. The UI cannot bypass that check.
    pub fn blocks_exit(&self, session: bool) -> bool {
        session && (self.recovering_sd_loss() || self.host_owned() && !self.safe_exit())
    }

    pub fn recovering_sd_loss(&self) -> bool {
        self.read_probe == 0x80 && self.offered[0] && self.accessed[0] && self.storage.sd_removed()
    }

    pub fn safe_exit(&self) -> bool {
        if self.recovering_sd_loss() {
            return (!self.offered[1] && !self.accessed[1] || self.ejected[1])
                && !self.eject_in_flight;
        }
        self.host_owned()
            && (0..2).all(|i| !self.accessed[i] || self.ejected[i])
            // TEST UNIT READY and REQUEST SENSE continue after eject.
            // Only the eject acknowledgement itself must finish first.
            && !self.eject_in_flight
    }

    // A host may still be discovering the second disk. Require an actual
    // completed eject for every offered medium, even before its first read.
    pub fn auto_return(&self) -> bool {
        self.safe_exit()
            && (self.recovering_sd_loss()
                || !self.internal_pending && (0..2).all(|i| !self.offered[i] || self.ejected[i]))
            && matches!(self.state, State::Command)
            && self.pending.is_none()
    }

    fn start(&mut self, cmd: Command, usb: &mut Usb) {
        self.mps = usb.bulk_mps();
        self.tag = cmd.tag;
        self.residue = cmd.size;
        self.remaining = 0;
        self.sent = 0;
        self.status = 0;
        self.lba = None;
        self.lun = usize::from(cmd.lun);
        let lun = self.lun;
        let (sectors, writable) = if self.ejected[lun] || (lun == 1 && self.internal_pending) {
            (0, false)
        } else {
            self.storage.capacity(lun)
        };
        let action = cmd.action(
            sectors,
            writable && (self.read_probe == 0 || lun == 0 && self.read_probe != 0x80),
            &mut self.sense[lun],
            &mut self.banks[self.bank][0],
        );
        if matches!(
            action,
            Action::Read { .. } | Action::Write { .. } | Action::Prevent(true)
        ) && sectors != 0
        {
            self.accessed[lun] = true;
        }
        if let Action::Write { lba, blocks } = action {
            // No media side effects until the CBW and CDB agree exactly.
            if cmd.input || u64::from(cmd.size) != u64::from(blocks) * 512 {
                self.status = 2;
                if cmd.size != 0 {
                    usb.set_bulk_halt(cmd.input, true);
                }
                self.state = State::Status;
                return;
            }
            self.lba = Some(u64::from(lba));
            self.remaining = cmd.size;
            self.received = 0;
            self.state = State::Write { sector: 0 };
            return;
        }
        if cmd.size == 0 {
            match action {
                Action::Prevent(value) => self.prevent[lun] = value,
                Action::Eject if self.prevent[lun] => {
                    self.sense[lun] = Sense(5, 0x53);
                    self.status = 1;
                }
                Action::Eject => {
                    self.eject_in_flight = sectors != 0;
                }
                // Each write finishes media programming before the CSW.
                Action::Sync => (),
                _ => (),
            }
        } else if matches!(action, Action::Prevent(_) | Action::Eject | Action::Sync) {
            self.status = 2;
        }
        let expected = match action {
            Action::Read { blocks, .. } => u64::from(blocks) * 512,
            Action::Reply(size) => size as u64,
            _ => 0,
        };
        if cmd.size != 0 && !cmd.input {
            if let Action::Fail(sense) = action {
                self.sense[lun] = sense;
            }
            self.status = if expected == 0 { 1 } else { 2 };
            usb.set_bulk_halt(false, true);
            self.state = State::Status;
            return;
        }
        if let Action::Fail(sense) = action {
            self.sense[lun] = sense;
            self.status = 1;
        } else if u64::from(cmd.size) < expected {
            self.status = 2;
        }
        self.remaining = expected.min(u64::from(cmd.size)) as u32;
        self.state = if self.remaining == 0 {
            self.end_data()
        } else {
            match action {
                Action::Read { lba, .. } => State::Read(u64::from(lba)),
                _ => State::Data {
                    at: 0,
                    end: self.remaining as usize,
                },
            }
        };
    }

    fn end_data(&self) -> State {
        if self.residue != 0 && self.sent.is_multiple_of(self.mps as u32) {
            State::ShortPacket
        } else {
            State::Status
        }
    }

    fn packet(&mut self, packet: &[u8]) {
        match self.state {
            State::Command => self.pending = Command::parse(packet),
            State::Write { sector } => {
                let at = self.received;
                if packet.len() == self.mps && at < 512 {
                    self.banks[self.bank][sector][at..at + self.mps].copy_from_slice(packet);
                    self.received += self.mps;
                } else {
                    // Reject the complete batch even if more packets follow.
                    self.received = usize::MAX;
                }
            }
            _ => (),
        }
    }

    // Successful media calls only. SysTick counts down at 48 MHz and
    // wraps every ~350 ms. A long stall may therefore be undercounted.
    fn record(&mut self, write: bool, blocks: usize, start: u32) {
        let ticks = start.wrapping_sub(storage::ticks()) & 0xff_ffff;
        let row = &mut self.profile[2 * self.lun + usize::from(write)];
        for (total, delta) in row.iter_mut().zip([1, blocks as u32, ticks / 48]) {
            *total = total.saturating_add(delta);
        }
    }

    fn batch(&self, internal_limit: usize) -> usize {
        let limit = if self.lun == 0 {
            FILE_BANK_SECTORS
        } else {
            internal_limit
        };
        (self.remaining as usize).div_ceil(512).min(limit)
    }

    fn write_step(&mut self, usb: &mut Usb, sector: usize) {
        if !core::mem::take(&mut usb.alternate.bulk_done) {
            usb.arm_bulk_out(512);
            return;
        }
        let blocks = self.batch(1);
        if core::mem::take(&mut self.received) != 512 {
            self.status = 2;
            usb.set_bulk_halt(false, true);
            self.state = State::Status;
            return;
        }
        if sector + 1 < blocks {
            self.state = State::Write { sector: sector + 1 };
            usb.arm_bulk_out(512);
            return;
        }
        // Arm the next sector before programming this bank. RX FIFO
        // backpressure bounds what can arrive while the CPU is in storage.
        let ready = self.bank;
        self.bank ^= 1;
        let bytes = (blocks * 512) as u32;
        self.remaining -= bytes;
        if self.remaining != 0 {
            usb.arm_bulk_out(512);
        }
        // The host may already have queued the entire OUT transfer.
        // Drain complete packets after a media fault, keeping the full
        // uncommitted residue and never touching the retired disk again.
        if let Some(lba) = self.lba {
            let start = storage::ticks();
            if self
                .storage
                .write(self.lun, lba, &self.banks[ready][..blocks])
            {
                self.record(true, blocks, start);
                self.residue -= bytes;
                self.lba = Some(lba + blocks as u64);
            } else {
                self.storage.retire(self.lun);
                self.sense[self.lun] = Sense(3, 0x0c);
                self.status = 1;
                self.lba = None;
            }
        }
        self.state = if self.remaining == 0 {
            State::Status
        } else {
            State::Write { sector: 0 }
        };
    }

    fn step(&mut self, usb: &mut Usb) {
        match self.state {
            State::Write { sector } => self.write_step(usb, sector),
            State::Command => {
                if core::mem::take(&mut usb.alternate.bulk_done) {
                    if let Some(command) = self.pending.take() {
                        self.start(command, usb);
                    } else {
                        usb.set_bulk_halt(true, true);
                        usb.set_bulk_halt(false, true);
                        self.state = State::ResetRequired;
                    }
                } else {
                    usb.arm_bulk_out(usb.bulk_mps());
                }
            }
            // bulk_in copies the previous bytes into the hardware FIFO
            // before returning. The sector buffer is already free for reuse.
            State::Read(lba) => {
                let limit = match self.read_probe {
                    0 | 0x80 if self.lun == 1 && self.storage.internal_mhz() == 24 => 8,
                    cap => usize::from(cap.clamp(1, 8)),
                };
                let blocks = self.batch(limit);
                self.bank ^= 1;
                let start = storage::ticks();
                if self
                    .storage
                    .read(self.lun, lba, &mut self.banks[self.bank][..blocks])
                {
                    self.record(false, blocks, start);
                    self.lba = Some(lba + blocks as u64);
                    self.state = State::Data {
                        at: 0,
                        end: self.remaining.min(blocks as u32 * 512) as usize,
                    };
                } else {
                    self.storage.retire(self.lun);
                    self.sense[self.lun] = if self.lun == 0 && self.recovering_sd_loss() {
                        NO_MEDIUM
                    } else {
                        MEDIUM_ERROR
                    };
                    self.status = 1;
                    self.state = self.end_data();
                }
            }
            State::Data { at, end } => {
                let next = if usb.sector_fifo || self.mps == 512 {
                    (at + 512).min(end)
                } else {
                    (at + 64).min(end)
                };
                if usb.bulk_in(&self.banks[self.bank].as_flattened()[at..next]) {
                    let sent = (next - at) as u32;
                    self.sent += sent;
                    self.remaining -= sent;
                    self.residue -= sent;
                    self.state = if next < end {
                        State::Data { at: next, end }
                    } else if self.remaining != 0 {
                        State::Read(self.lba.unwrap())
                    } else {
                        self.end_data()
                    };
                }
            }
            State::ShortPacket if usb.bulk_in(&[]) => self.state = State::Status,
            State::Status => {
                let mut csw = *b"USBS\0\0\0\0\0\0\0\0\0";
                csw[4..8].copy_from_slice(&self.tag);
                csw[8..12].copy_from_slice(&self.residue.to_le_bytes());
                csw[12] = self.status;
                if usb.bulk_in(&csw) {
                    self.state = State::StatusInFlight;
                }
            }
            State::StatusInFlight if read(DIEPCTL1) & EP_ENABLE == 0 => {
                // A reset before CSW completion must leave the disk owned.
                if self.read_probe == 0x80
                    && (self.eject_in_flight || self.recovering_sd_loss())
                    && read(DIEPINT1) & TRANSFER_DONE == 0
                {
                    return;
                }
                if core::mem::take(&mut self.eject_in_flight) {
                    self.ejected[self.lun] = true;
                }
                self.state = if self.status == 2 {
                    State::ResetRequired
                } else {
                    State::Command
                };
            }
            _ => {}
        }
    }
}

impl Usb {
    pub fn file_bus_idle(&self) -> bool {
        self.configured
            && !self.alternate.bulk_done
            && !self.alternate.bulk_reset
            && !self.alternate.stopping_out
            && !self.alternate.halt_in
            && !self.alternate.halt_out
            && !self.control_pending()
            && read(GINTSTS) & (BUS_RESET | RX_READY) == 0
    }

    pub fn poll_file(&mut self, file: &mut File<'_>) {
        let epoch = self.alternate.epoch;
        self.poll_alternate(|packet| file.packet(packet));
        let reset = core::mem::take(&mut self.alternate.bulk_reset);
        if epoch != self.alternate.epoch || reset {
            file.resets = file.resets.saturating_add(1);
            if reset {
                self.stop_out(BULK_OUT);
            }
            self.alternate.bulk_done = false;
            file.pending = None;
            file.eject_in_flight = false;
            file.received = 0;
            file.state = State::Command;
            if reset && stop_in(DIEPCTL1) {
                let fifo = u32::from(self.dedicated_fifos);
                write(GRSTCTL, FLUSH_TX | (fifo << 6));
                wait(GRSTCTL, FLUSH_TX, 0, 128);
            }
        }
        if self.running {
            let halt = if self.alternate.halt_out { STALL } else { 0 };
            self.service_out_stop(BULK_OUT, self.bulk_ctl() | halt);
        }
        if self.configured && self.session() {
            file.step(self);
        }
    }
}
