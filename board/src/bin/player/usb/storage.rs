pub(super) use crate::media::ticks;
use crate::media::{Bus, internal::Internal};
use opendac_board::{
    fat::BlockDevice,
    sd::{Controller, Error, Limits, OwnedCard},
};

pub(super) struct Storage {
    internal: Option<Internal>,
    card: Option<OwnedCard<Controller<Bus>>>,
    sd_removed: bool,
    sd_retired: bool,
    sd_reset_deferred: bool,
    retirement_failed: bool,
    pub diagnostics: Option<opendac_board::emmc::Diagnostics>,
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
                    if card.start_removable().is_ok() {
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
            internal: Internal::open_file(),
            card,
            sd_removed: false,
            sd_retired: false,
            sd_reset_deferred: false,
            retirement_failed,
            diagnostics: None,
        }
    }

    pub fn sd_width(&self) -> u8 {
        self.card.as_ref().map_or(0, OwnedCard::bus_width)
    }

    pub fn internal_mhz(&mut self) -> u8 {
        self.internal.as_mut().map_or(0, Internal::clock_mhz)
    }
    pub fn present(&self) -> bool {
        !self.sd_retired && self.card.is_some() || self.internal.is_some()
    }

    pub fn defer_sd_reset(&mut self) {
        if self.internal.is_some()
            && let Some(card) = &mut self.card
        {
            card.defer_abort_reset();
            self.sd_reset_deferred = true;
        }
    }

    pub fn release(&mut self) -> bool {
        if self.sd_reset_deferred {
            self.retire(1);
            self.sd_reset_deferred = false;
        }
        self.retire(0);
        self.retire(1);
        !self.retirement_failed
    }

    pub fn retire(&mut self, lun: usize) {
        if lun == 1 {
            if let Some(mut device) = self.internal.take() {
                self.retirement_failed |= !device.release();
                self.diagnostics = device.diagnostics();
            }
        } else if self.sd_reset_deferred {
            self.sd_retired = true;
        } else if let Some(card) = self.card.take() {
            self.retirement_failed |= card.finish_removable().is_err();
        }
    }

    pub fn sd_removed(&self) -> bool {
        self.sd_removed
    }

    pub fn poll_retired_sd(&mut self) {
        // A media fault can retire the LUN before GPIO signals removal.
        // Deferred retirement still owns the controller and its detect latch.
        if self.sd_retired
            && !self.sd_removed
            && let Some(card) = &mut self.card
        {
            self.sd_removed = card.removal_detected();
        }
    }

    pub fn capacity(&mut self, lun: usize) -> (u64, bool) {
        if lun == 1 {
            return self
                .internal
                .as_ref()
                .map_or((0, false), |device| (device.sectors(), true));
        }
        if self.sd_retired {
            return (0, false);
        }
        if let Some(Err(error)) = self.card.as_mut().map(BlockDevice::check_media) {
            self.sd_removed |= error == Error::Removed;
            self.retire(lun);
        }
        self.card
            .as_ref()
            .map_or((0, false), |card| (card.sectors(), !card.write_protected()))
    }

    pub fn read(&mut self, lun: usize, lba: u64, data: &mut [[u8; 512]]) -> bool {
        if lun == 1 {
            return self
                .internal
                .as_mut()
                .is_some_and(|device| device.read_batch(lba, data));
        }
        let Some(card) = &mut self.card else {
            return false;
        };
        let result = card.read_batch(lba, data);
        if let Err(error) = result {
            self.sd_removed |= error == Error::Removed;
        }
        result.is_ok()
    }

    pub fn write(&mut self, lun: usize, lba: u64, data: &[[u8; 512]]) -> bool {
        if lun == 1 {
            return self
                .internal
                .as_mut()
                .is_some_and(|device| device.write(lba, &data[0]));
        }
        lun == 0
            && self
                .card
                .as_mut()
                .is_some_and(|card| card.write_sectors(lba, data).is_ok())
    }
}
