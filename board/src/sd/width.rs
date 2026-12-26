//! Negotiated SD bus width for the initialized native session.

use super::{APP_CMD, Command, Controller, Error, OwnedCard, Registers};
use crate::fat::BlockDevice;

pub(super) const SCR_BYTES: usize = 8;
pub(super) const SCR_WORDS: u16 = (SCR_BYTES / 4) as u16;

fn scr_supports_wide(bytes: &[u8; SCR_BYTES]) -> Result<bool, Error> {
    // The first wire byte is in the low byte of the first FIFO word.
    // SCR_STRUCTURE is bits 63:60, SD_BUS_WIDTHS is bits 51:48.
    if bytes[0] >> 4 != 0 || bytes[1] & 1 == 0 {
        return Err(Error::WidthValidation);
    }
    Ok(bytes[1] & 4 != 0)
}

impl<R: Registers> OwnedCard<Controller<R>> {
    /// Negotiate four-bit signaling on an idle, one-bit session at 24 MHz.
    /// Returns false for a valid SCR advertising only one-bit support.
    /// On error the session is invalidated. The caller must check retirement.
    pub fn enable_wide(&mut self) -> Result<bool, Error> {
        self.host.require_checked_retirement();
        self.check_media()?;
        let result = (|| {
            self.host.width_ctype(false, false)?;
            self.width_app_prefix()?;
            self.r1(Command::SendScr)?;
            let mut scr = [0; SCR_BYTES];
            self.receive_bytes(&mut scr)?;
            if !scr_supports_wide(&scr)? {
                return Ok(false);
            }
            self.change_width(true)?;
            Ok(true)
        })();
        result.inspect_err(|_| self.invalidate())
    }

    /// Restore one-bit signaling on an idle, four-bit session at 24 MHz.
    /// On error the session is invalidated. The caller must check retirement.
    pub fn restore_narrow(&mut self) -> Result<(), Error> {
        self.host.require_checked_retirement();
        self.check_media()?;
        let result = self
            .host
            .width_ctype(true, false)
            .and_then(|()| self.change_width(false));
        result.inspect_err(|_| self.invalidate())
    }

    fn width_app_prefix(&mut self) -> Result<(), Error> {
        let cmd = Command::AppSelected(self.rca);
        if self.r1(cmd)? & APP_CMD == 0 {
            return Err(Error::BadResponse(cmd));
        }
        Ok(())
    }

    #[inline(never)]
    fn change_width(&mut self, four: bool) -> Result<(), Error> {
        let mut baseline = [0; 512];
        self.width_read(&mut baseline)?;
        // A repeated FIFO word is weak evidence that all data lines work.
        if baseline.chunks_exact(4).all(|word| word == &baseline[..4]) {
            return Err(Error::WidthValidation);
        }

        self.width_app_prefix()?;
        self.r1(Command::SetBusWidth(four))?;
        self.host.width_ctype(four, true)?;

        let mut sector = [0; 512];
        self.width_read(&mut sector)?;
        if sector != baseline {
            return Err(Error::WidthValidation);
        }
        self.wide = four;
        Ok(())
    }

    fn width_read(&mut self, sector: &mut [u8; 512]) -> Result<(), Error> {
        // Private scratch buffers can receive data without the staging copy
        // that protects the caller's buffer in BlockDevice::read_sector.
        self.r1(Command::Read(0))?;
        self.receive_bytes(sector)
    }
}

#[cfg(test)]
pub(super) fn model_recover_one_bit<R: Registers>(
    mut host: Controller<R>,
    reset_card: impl FnOnce(&mut Controller<R>) -> Result<(), Error>,
    limits: super::Limits,
    lba: u64,
    expected: &[u8; 512],
) -> Result<OwnedCard<Controller<R>>, Error> {
    host.power_off_checked()?;
    // The fake supplies independent evidence of card reset or replacement.
    reset_card(&mut host)?;
    host.prepare()?;
    let mut card = OwnedCard::init_owned(host, limits).map_err(|(error, _)| error)?;
    let mut sector = [0; 512];
    card.read_sector(lba, &mut sector)?;
    if sector != *expected {
        card.invalidate();
        return Err(Error::WidthValidation);
    }
    Ok(card)
}

#[test]
fn scr_requires_supported_structure_and_mandatory_one_bit() {
    let four = [0x02, 0x85, 0x80, 0x43, 0x21, 0x65, 0x87, 0xa9];
    assert_eq!(scr_supports_wide(&four), Ok(true));
    let mut one = four;
    one[1] &= !4;
    assert_eq!(scr_supports_wide(&one), Ok(false));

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
        assert_eq!(scr_supports_wide(&invalid), Err(Error::WidthValidation));
    }
}
