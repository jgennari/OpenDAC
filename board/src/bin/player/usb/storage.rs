use crate::media::Bus;
use opendac_board::{
    fat::BlockDevice,
    sd::{Controller, Limits, OwnedCard},
};

pub(super) struct Storage {
    card: Option<OwnedCard<Controller<Bus>>>,
    retirement_failed: bool,
}

impl Storage {
    pub fn new() -> Self {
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

    pub fn capacity(&mut self, lun: usize) -> (u64, bool) {
        if lun != 0 {
            return (0, false);
        }
        if self
            .card
            .as_mut()
            .is_some_and(|card| card.check_media().is_err())
        {
            self.release();
        }
        self.card
            .as_ref()
            .map_or((0, false), |card| (card.sectors(), !card.write_protected()))
    }

    pub fn read(&mut self, lun: usize, lba: u64, data: &mut [u8; 512]) -> bool {
        lun == 0
            && self
                .card
                .as_mut()
                .is_some_and(|card| card.read_sector(lba, data).is_ok())
    }

    pub fn write(&mut self, lun: usize, lba: u64, data: &[u8; 512]) -> bool {
        lun == 0
            && self
                .card
                .as_mut()
                .is_some_and(|card| card.write_sector(lba, data).is_ok())
    }
}
