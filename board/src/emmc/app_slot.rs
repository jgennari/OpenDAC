//! Experimental primary-slot reader. Opt in with
//! `RUSTFLAGS="--cfg opendac_experimental_app_slot"`.
//!
//! Loader LBA 0 is the primary 11 MiB slot. Loader LBA 26624 is the
//! secondary (docs/recovery.md). The stock region reader adds 8192 sectors
//! (docs/development/internal-storage.md), and the retail simulator puts
//! the primary at that offset (sim/src/nano/emmc.rs). Extending this bias
//! from the FAT mapping to the whole primary slot is an experimental
//! assumption. The raw Loader mapping is unsupported here.

use super::{Emmc, LOADER_OFFSET, USER_START};
use crate::sd::Registers;

const SECTOR_BYTES: usize = 512;
pub const PRIMARY_SECTORS: u32 = (opendac::nano_layout::SLOT_BYTES / SECTOR_BYTES) as u32;
const PRIMARY_START: u32 = LOADER_OFFSET;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Inactive,
    UnverifiedMapping,
    InvalidReference,
    OutOfBounds,
    Transfer,
}

/// Read-only access to an experimental primary-slot mapping. Borrows an
/// already identified controller exclusively. Uses only single-sector CMD17.
pub struct PrimarySlot<'a, R> {
    device: &'a mut Emmc<R>,
    faulted: bool,
}

impl<'a, R: Registers> PrimarySlot<'a, R> {
    /// Check the shifted FAT mapping and match all 512 bytes of the slot's
    /// first sector against an independently verified Loader primary image.
    /// The reference must never come from this SDMMC1 session. This check
    /// corroborates the modeled translation at the header. Physical mapping
    /// and the contents of the remaining sectors require separate validation.
    ///
    /// Discard scratch on failure. Retire the controller session on a transfer
    /// error before using it again.
    pub fn verify(
        device: &'a mut Emmc<R>,
        expected_header: &[u8; SECTOR_BYTES],
        scratch: &mut [u8; SECTOR_BYTES],
    ) -> Result<Self, Error> {
        if !device.active {
            return Err(Error::Inactive);
        }
        if device.partition != USER_START {
            return Err(Error::UnverifiedMapping);
        }
        if &expected_header[0x1f8..] != b"RKnanoFW" {
            return Err(Error::InvalidReference);
        }

        // Check the entire slot against capacity and command addressing
        // limits before probing even the first sector.
        command_argument(PRIMARY_SECTORS - 1, device.sectors, device.byte_addressed)?;
        let mut slot = Self {
            device,
            faulted: false,
        };
        slot.read_sector(0, scratch)?;
        if scratch != expected_header {
            return Err(Error::UnverifiedMapping);
        }
        Ok(slot)
    }

    /// Poll the service-aware bus between sectors and verification chunks.
    pub fn checkpoint(&mut self) {
        self.device.regs.now_us();
    }

    /// Read one primary-relative 512-byte sector. Discard output on error.
    /// A transfer failure disables this reader. Retire the controller
    /// session before attempting another operation on it.
    pub fn read_sector(&mut self, sector: u32, out: &mut [u8; SECTOR_BYTES]) -> Result<(), Error> {
        if self.faulted {
            return Err(Error::Inactive);
        }
        let arg = command_argument(sector, self.device.sectors, self.device.byte_addressed)?;
        let result = self
            .device
            .command(17, arg, true, false)
            .and_then(|_| self.device.read_data(out));
        if result.is_err() {
            self.faulted = true;
            return Err(Error::Transfer);
        }
        Ok(())
    }
}

fn command_argument(sector: u32, capacity: u32, byte_addressed: bool) -> Result<u32, Error> {
    let physical = PRIMARY_START
        .checked_add(sector)
        .ok_or(Error::OutOfBounds)?;
    if sector >= PRIMARY_SECTORS || physical >= capacity {
        return Err(Error::OutOfBounds);
    }
    if byte_addressed {
        physical
            .checked_mul(SECTOR_BYTES as u32)
            .ok_or(Error::OutOfBounds)
    } else {
        Ok(physical)
    }
}

#[cfg(test)]
mod tests;
