//! Local FAT and USB share this checked partition view, never a raw device.
use super::{Bus, storage::PlaybackBus};
use opendac_board::{
    emmc::{Emmc, USER_END, USER_START},
    fat::BlockDevice,
    sd::{self, Registers},
};

pub(crate) struct Internal<R = Bus> {
    device: Emmc<R>,
    healthy: bool,
}

impl Internal {
    #[inline(never)]
    pub(crate) fn open() -> Option<Self> {
        Some(Self {
            device: Emmc::open(Bus::new())?,
            healthy: true,
        })
    }
    pub(crate) fn open_file() -> Option<Self> {
        Some(Self {
            device: Emmc::open_file(Bus::new())?,
            healthy: true,
        })
    }
    pub(crate) fn read_batch(&mut self, lba: u64, out: &mut [[u8; 512]]) -> bool {
        if out.is_empty()
            || lba
                .checked_add(out.len() as u64)
                .is_none_or(|end| end > self.sectors())
        {
            return false;
        }
        let Ok(start) = self.physical(lba) else {
            return false;
        };
        self.healthy = self.device.read_batch(start, out);
        self.healthy
    }
    pub(crate) fn diagnostics(&self) -> Option<opendac_board::emmc::Diagnostics> {
        self.device.diagnostics()
    }
    pub(crate) fn clock_mhz(&mut self) -> u8 {
        self.device.clock_mhz()
    }
    pub(crate) fn probe(metrics: &mut [u32; 4]) -> Option<Self> {
        Some(Self {
            device: Emmc::probe(Bus::new(), metrics)?,
            healthy: true,
        })
    }
}

impl<R: Registers> Internal<R> {
    pub(crate) fn release(&mut self) -> bool {
        self.healthy = false;
        self.device.release()
    }
    fn physical(&self, lba: u64) -> Result<u32, sd::Error> {
        if !self.healthy {
            return Err(sd::Error::Invalidated);
        }
        if lba >= self.sectors() {
            return Err(sd::Error::OutOfRange);
        }
        Ok(self.device.start() + lba as u32)
    }
    pub(crate) fn write(&mut self, lba: u64, data: &[u8; 512]) -> bool {
        let Ok(physical) = self.physical(lba) else {
            return false;
        };
        self.healthy = self.device.write(physical, data);
        self.healthy
    }
}

impl<R: Registers> BlockDevice for Internal<R> {
    type Error = sd::Error;
    fn sectors(&self) -> u64 {
        u64::from(USER_END - USER_START)
    }
    fn check_media(&mut self) -> Result<(), Self::Error> {
        if self.healthy {
            Ok(())
        } else {
            Err(sd::Error::Invalidated)
        }
    }
    fn read_sector(&mut self, lba: u64, out: &mut [u8; 512]) -> Result<(), Self::Error> {
        let physical = self.physical(lba)?;
        self.healthy = self.device.read(physical, out);
        self.check_media()
    }
}

impl<R: Registers> opendac_board::preferences::Storage for Internal<R> {
    fn read_sector(&mut self, lba: u32, data: &mut [u8; 512]) -> bool {
        BlockDevice::read_sector(self, lba.into(), data).is_ok()
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; 512]) -> bool {
        self.write(lba.into(), data)
    }
}

impl<'a> Internal<PlaybackBus<'a>> {
    pub(super) fn open_independent(bus: PlaybackBus<'a>) -> Result<Self, bool> {
        Ok(Self {
            device: Emmc::open_independent(bus)?,
            healthy: true,
        })
    }

    pub(super) fn retire_independent(&mut self) -> bool {
        self.release() || self.device.abandon()
    }
}
