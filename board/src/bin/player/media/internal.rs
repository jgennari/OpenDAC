//! Local FAT and USB share this checked partition view, never a raw device.
use super::Bus;
use opendac_board::{
    emmc::{Emmc, USER_END, USER_START},
    fat::BlockDevice,
    sd,
};

pub(crate) struct Internal {
    device: Emmc<Bus>,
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
    pub(crate) fn clock_mhz(&mut self) -> u8 {
        self.device.clock_mhz()
    }
    fn batch_start(&self, lba: u64, len: usize) -> Option<u32> {
        let end = lba.checked_add(len as u64)?;
        if len == 0 || end > self.sectors() {
            return None;
        }
        self.physical(lba).ok()
    }
    pub(crate) fn read_batch(&mut self, lba: u64, out: &mut [[u8; 512]]) -> bool {
        let Some(start) = self.batch_start(lba, out.len()) else {
            return false;
        };
        self.healthy = self.device.read_batch(start, out);
        self.healthy
    }
    pub(crate) fn write_batch(&mut self, lba: u64, data: &[[u8; 512]]) -> bool {
        let Some(start) = self.batch_start(lba, data.len()) else {
            return false;
        };
        self.healthy = self.device.write_batch(start, data);
        self.healthy
    }
    pub(crate) fn probe(metrics: &mut [u32; 4]) -> Option<Self> {
        Some(Self {
            device: Emmc::probe(Bus::new(), metrics)?,
            healthy: true,
        })
    }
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

impl BlockDevice for Internal {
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

impl opendac_board::preferences::Storage for Internal {
    fn read_sector(&mut self, lba: u32, data: &mut [u8; 512]) -> bool {
        BlockDevice::read_sector(self, lba.into(), data).is_ok()
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; 512]) -> bool {
        self.write(lba.into(), data)
    }
}
