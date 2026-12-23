#[path = "bot.rs"]
mod bot;

use super::*;
use crate::media::Bus;
use bot::{Action, Command, MEDIUM_ERROR, Sense};
use opendac_board::{
    fat::BlockDevice,
    sd::{Controller, Limits, OwnedCard},
};

enum State {
    Command,
    Read(u64),
    Data { at: usize, end: usize },
    ShortPacket,
    Status,
    StatusInFlight,
    ResetRequired,
}

pub struct File<'a> {
    card: Option<OwnedCard<Controller<Bus>>>,
    sector: &'a mut [u8; 512],
    state: State,
    sense: Sense,
    pending: Option<Command>,
    tag: [u8; 4],
    residue: u32,
    remaining: u32,
    sent: u32,
    lba: Option<u64>,
    status: u8,
    retirement_failed: bool,
}

impl<'a> File<'a> {
    pub fn new(sector: &'a mut [u8; 512]) -> Self {
        let mut host = Controller::new(Bus::new());
        host.require_checked_retirement();
        let mut retirement_failed = false;
        let card = if host.prepare().is_ok() {
            match OwnedCard::init_owned(
                host,
                Limits {
                    polls: 50_000,
                    attempts: 256,
                },
            ) {
                Ok(mut card) => {
                    if card.start_fast_io().is_ok() {
                        Some(card)
                    } else {
                        retirement_failed = card.into_host().power_off_checked().is_err();
                        None
                    }
                }
                Err((_, mut host)) => {
                    retirement_failed = host.power_off_checked().is_err();
                    None
                }
            }
        } else {
            retirement_failed = host.retirement_failed();
            None
        };
        Self {
            card,
            sector,
            state: State::Command,
            sense: Sense(0, 0),
            pending: None,
            tag: [0; 4],
            residue: 0,
            remaining: 0,
            sent: 0,
            lba: None,
            status: 0,
            retirement_failed,
        }
    }

    pub fn present(&self) -> bool {
        self.card.is_some()
    }

    pub fn release(&mut self) -> bool {
        if let Some(card) = self.card.take() {
            self.retirement_failed |= card.into_host().power_off_checked().is_err();
        }
        !self.retirement_failed
    }

    fn start(&mut self, cmd: Command, usb: &mut Usb) {
        self.tag = cmd.tag;
        self.residue = cmd.size;
        self.remaining = 0;
        self.sent = 0;
        self.status = 0;
        self.lba = None;
        if self
            .card
            .as_mut()
            .is_some_and(|card| card.check_media().is_err())
        {
            self.release();
        }
        let sectors = self.card.as_ref().map_or(0, BlockDevice::sectors);
        let action = cmd.action(sectors, &mut self.sense, self.sector);
        let expected = match action {
            Action::Read { blocks, .. } => u64::from(blocks) * 512,
            Action::Reply(size) => size as u64,
            _ => 0,
        };
        if cmd.size != 0 && !cmd.input {
            if let Action::Fail(sense) = action {
                self.sense = sense;
            }
            self.status = if expected == 0 { 1 } else { 2 };
            usb.set_bulk_halt(false, true);
            self.state = State::Status;
            return;
        }
        if let Action::Fail(sense) = action {
            self.sense = sense;
            self.status = 1;
        } else if u64::from(cmd.size) < expected {
            self.status = 2;
        }
        self.remaining = expected.min(u64::from(cmd.size)) as u32;
        self.state = if self.remaining == 0 {
            self.end_data()
        } else {
            match action {
                Action::Read { lba, .. } => {
                    self.lba = Some(u64::from(lba) + 1);
                    State::Read(u64::from(lba))
                }
                _ => State::Data {
                    at: 0,
                    end: self.remaining as usize,
                },
            }
        };
    }

    fn end_data(&self) -> State {
        if self.residue != 0 && self.sent.is_multiple_of(64) {
            State::ShortPacket
        } else {
            State::Status
        }
    }

    fn step(&mut self, usb: &mut Usb) {
        match self.state {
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
                    usb.arm_bulk_out();
                }
            }
            // bulk_in copies the previous bytes into the hardware FIFO
            // before returning. The sector buffer is already free for reuse.
            State::Read(lba) => {
                if self
                    .card
                    .as_mut()
                    .is_some_and(|card| card.read_sector(lba, self.sector).is_ok())
                {
                    self.state = State::Data {
                        at: 0,
                        end: self.remaining.min(512) as usize,
                    };
                } else {
                    self.release();
                    self.sense = MEDIUM_ERROR;
                    self.status = 1;
                    self.state = self.end_data();
                }
            }
            State::Data { at, end } => {
                let next = if usb.sector_fifo {
                    end
                } else {
                    (at + 64).min(end)
                };
                if usb.bulk_in(&self.sector[at..next]) {
                    let sent = (next - at) as u32;
                    self.sent += sent;
                    self.remaining -= sent;
                    self.residue -= sent;
                    self.state = if next < end {
                        State::Data { at: next, end }
                    } else if self.remaining != 0 {
                        let lba = self.lba.unwrap();
                        self.lba = Some(lba + 1);
                        State::Read(lba)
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
    pub fn poll_file(&mut self, file: &mut File<'_>) {
        let epoch = self.alternate.epoch;
        self.poll_alternate(|packet| {
            if matches!(file.state, State::Command) {
                file.pending = Command::parse(packet);
            }
        });
        let reset = core::mem::take(&mut self.alternate.bulk_reset);
        if epoch != self.alternate.epoch || reset {
            if reset {
                self.stop_out(BULK_OUT);
            }
            self.alternate.bulk_done = false;
            file.pending = None;
            file.state = State::Command;
            if reset && stop_in(DIEPCTL1) {
                let fifo = u32::from(self.dedicated_fifos);
                write(GRSTCTL, FLUSH_TX | (fifo << 6));
                wait(GRSTCTL, FLUSH_TX, 0, 128);
            }
        }
        if self.running {
            let halt = if self.alternate.halt_out { STALL } else { 0 };
            self.service_out_stop(BULK_OUT, BULK | halt);
        }
        if self.configured && self.session() {
            file.step(self);
        }
    }
}
