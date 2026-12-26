//! Test-only model of a read-only width probe after normal card identification.

use super::{APP_CMD, Command, Controller, Error, Limits, OwnedCard, Registers};
use crate::fat::BlockDevice;

pub(super) const SCR_BYTES: usize = 8;
pub(super) const SCR_WORDS: u16 = (SCR_BYTES / 4) as u16;

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Width {
    One,
    Four,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum ProbeError {
    Transport(Error),
    InvalidScr,
    SectorMismatch,
}

impl From<Error> for ProbeError {
    fn from(error: Error) -> Self {
        Self::Transport(error)
    }
}

fn scr_width(bytes: &[u8]) -> Result<Width, ProbeError> {
    let bytes: &[u8; SCR_BYTES] = bytes.try_into().map_err(|_| ProbeError::InvalidScr)?;
    // SCR is sent most-significant byte first. The controller's FIFO packs
    // the first wire byte in the low byte of a word (the sector path order).
    // SCR_STRUCTURE is bits 63:60, SD_BUS_WIDTHS is bits 51:48.
    if bytes[0] >> 4 != 0 || bytes[1] & 1 == 0 {
        return Err(ProbeError::InvalidScr);
    }
    Ok(if bytes[1] & 4 != 0 {
        Width::Four
    } else {
        Width::One
    })
}

impl<R: Registers> OwnedCard<Controller<R>> {
    pub(super) fn model_probe_width(
        &mut self,
        lba: u64,
        expected: &[u8; 512],
    ) -> Result<Width, ProbeError> {
        self.host.require_checked_retirement();
        self.check_media()?;
        let result = (|| {
            self.width_app_prefix()?;
            self.r1(Command::SendScr)?;
            let mut scr = [0; SCR_BYTES];
            self.receive_bytes(&mut scr)?;
            let width = scr_width(&scr)?;
            if width == Width::Four {
                self.width_app_prefix()?;
                self.r1(Command::SetFourBit)?;
                self.host.model_set_four_bit()?;
                self.verify_probe_sector(lba, expected)?;
            }
            Ok(width)
        })();
        if result.is_err() && self.sectors != 0 {
            self.invalidate();
        }
        result
    }

    fn width_app_prefix(&mut self) -> Result<(), Error> {
        let cmd = Command::AppSelected(self.rca);
        if self.r1(cmd)? & APP_CMD == 0 {
            return Err(Error::BadResponse(cmd));
        }
        Ok(())
    }

    fn verify_probe_sector(&mut self, lba: u64, expected: &[u8; 512]) -> Result<(), ProbeError> {
        // Scratch storage is never handed to a caller, even on a clean transfer
        // that disagrees with the reference.
        let mut sector = [0; 512];
        self.read_sector(lba, &mut sector)?;
        if sector != *expected {
            return Err(ProbeError::SectorMismatch);
        }
        Ok(())
    }
}

pub(super) fn model_recover_one_bit<R: Registers>(
    mut host: Controller<R>,
    reset_card: impl FnOnce(&mut Controller<R>) -> Result<(), Error>,
    limits: Limits,
    lba: u64,
    expected: &[u8; 512],
) -> Result<OwnedCard<Controller<R>>, ProbeError> {
    host.power_off_checked()?;
    // Controller reset alone is insufficient. The register fake supplies
    // independent evidence of card reset or replacement before another CMD0.
    reset_card(&mut host)?;
    host.prepare()?;
    let mut card = OwnedCard::init_owned(host, limits).map_err(|(error, _)| error)?;
    if let Err(error) = card.verify_probe_sector(lba, expected) {
        if card.sectors != 0 {
            card.invalidate();
        }
        return Err(error);
    }
    Ok(card)
}

#[test]
fn scr_requires_exact_length_supported_structure_and_mandatory_one_bit() {
    let four = [0x02, 0x85, 0x80, 0x43, 0x21, 0x65, 0x87, 0xa9];
    assert_eq!(scr_width(&four), Ok(Width::Four));
    let mut one = four;
    one[1] &= !4;
    assert_eq!(scr_width(&one), Ok(Width::One));

    let mut unknown_structure = four;
    unknown_structure[0] |= 0x10;
    let mut missing_one_bit = four;
    missing_one_bit[1] &= !1;
    let mut reversed = four;
    reversed.reverse();
    let mut reversed_words = four;
    for word in reversed_words.chunks_exact_mut(4) {
        word.reverse();
    }
    for invalid in [unknown_structure, missing_one_bit, reversed, reversed_words] {
        assert_eq!(scr_width(&invalid), Err(ProbeError::InvalidScr));
    }
    assert_eq!(scr_width(&four[..7]), Err(ProbeError::InvalidScr));
    assert_eq!(scr_width(&[0; 9]), Err(ProbeError::InvalidScr));
}
