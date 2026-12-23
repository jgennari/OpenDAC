//! SCSI command selection for the SD and internal direct-access LUNs.

#[derive(Clone, Copy)]
pub(super) struct Command {
    pub tag: [u8; 4],
    pub size: u32,
    pub input: bool,
    pub lun: u8,
    cdb: [u8; 16],
    len: u8,
}

pub(super) enum Action {
    Reply(usize),
    Read { lba: u32, blocks: u32 },
    Write { lba: u32, blocks: u32 },
    Prevent(bool),
    Eject,
    Sync,
    Complete,
    Fail(Sense),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Sense(pub u8, pub u8);

pub(super) const NO_MEDIUM: Sense = Sense(2, 0x3a);
pub(super) const MEDIUM_ERROR: Sense = Sense(3, 0x11);
const INVALID_COMMAND: Sense = Sense(5, 0x20);
const INVALID_FIELD: Sense = Sense(5, 0x24);
const INVALID_LBA: Sense = Sense(5, 0x21);
const WRITE_PROTECTED: Sense = Sense(7, 0x27);

impl Command {
    pub fn parse(packet: &[u8]) -> Option<Self> {
        let packet: &[u8; 31] = packet.try_into().ok()?;
        if &packet[..4] != b"USBC"
            || packet[12] & 0x7f != 0
            || packet[13] > 1
            || !(1..=16).contains(&packet[14])
        {
            return None;
        }
        Some(Self {
            tag: packet[4..8].try_into().ok()?,
            size: u32::from_le_bytes(packet[8..12].try_into().ok()?),
            input: packet[12] & 0x80 != 0,
            lun: packet[13],
            len: packet[14],
            cdb: packet[15..].try_into().ok()?,
        })
    }

    pub fn action(
        self,
        sectors: u64,
        writable: bool,
        sense: &mut Sense,
        reply: &mut [u8],
    ) -> Action {
        let cdb = self.cdb;
        let opcode = cdb[0];
        let min_len = match opcode >> 5 {
            0 => 6,
            1 | 2 => 10,
            4 => 16,
            5 => 12,
            _ => return Action::Fail(INVALID_COMMAND),
        };
        if self.len < min_len {
            return Action::Fail(INVALID_FIELD);
        }
        match opcode {
            0x12 if cdb[1] == 0 && cdb[2] == 0 && cdb[3] == 0 => {
                reply[..36]
                    .copy_from_slice(b"\0\x80\x04\x02\x1f\0\0\0EchoLab Nano SD Reader  1.00");
                if self.lun == 1 {
                    reply[16..32].copy_from_slice(b"Internal Storage");
                }
                Action::Reply(36.min(usize::from(cdb[4])))
            }
            0x12 if cdb[1] == 1 && cdb[2] == 0 && cdb[3] == 0 => {
                reply[..5].copy_from_slice(&[0, 0, 0, 1, 0]);
                Action::Reply(5.min(usize::from(cdb[4])))
            }
            0x03 if cdb[1] == 0 => {
                reply[..18].fill(0);
                reply[0] = 0x70;
                reply[2] = sense.0;
                reply[7] = 10;
                reply[12] = sense.1;
                *sense = Sense(0, 0);
                Action::Reply(18.min(usize::from(cdb[4])))
            }
            0x1a if cdb[1] & !8 == 0 && cdb[2] == 0x3f && cdb[3] == 0 => {
                reply[..4].copy_from_slice(&[3, 0, if writable { 0 } else { 0x80 }, 0]);
                Action::Reply(4.min(usize::from(cdb[4])))
            }
            0x5a if cdb[1] & !8 == 0 && cdb[2] == 0x3f && cdb[3] == 0 => {
                reply[..8].copy_from_slice(&[0, 6, 0, if writable { 0 } else { 0x80 }, 0, 0, 0, 0]);
                Action::Reply(8.min(usize::from(u16::from_be_bytes([cdb[7], cdb[8]]))))
            }
            0x1e if cdb[1..4] == [0; 3] && cdb[4] & !1 == 0 => Action::Prevent(cdb[4] != 0),
            0x1b if cdb[1..4] == [0; 3] && cdb[4] & !3 == 0 => {
                if cdb[4] == 2 {
                    Action::Eject
                } else {
                    Action::Complete
                }
            }
            0x35 if cdb[1] == 0 && cdb[2..9] == [0; 7] => {
                if sectors == 0 {
                    Action::Fail(NO_MEDIUM)
                } else {
                    Action::Sync
                }
            }
            0x04 | 0x0a | 0x15 | 0x2e | 0x41 | 0x42 | 0x55 | 0x93 => Action::Fail(WRITE_PROTECTED),
            0x00 | 0x23 | 0x25 | 0x28 | 0xa8 | 0x2a | 0xaa | 0x8a if sectors == 0 => {
                Action::Fail(NO_MEDIUM)
            }
            0x00 => Action::Complete,
            0x23 => {
                reply[..12].copy_from_slice(&[0, 0, 0, 8, 0, 0, 0, 0, 2, 0, 2, 0]);
                reply[4..8]
                    .copy_from_slice(&(sectors.min(u64::from(u32::MAX)) as u32).to_be_bytes());
                Action::Reply(12.min(usize::from(u16::from_be_bytes([cdb[7], cdb[8]]))))
            }
            0x25 if cdb[8] == 0 && cdb[2..6] == [0; 4] => {
                reply[..4].copy_from_slice(
                    &((sectors - 1).min(u64::from(u32::MAX)) as u32).to_be_bytes(),
                );
                reply[4..8].copy_from_slice(&512u32.to_be_bytes());
                Action::Reply(8)
            }
            0x28 | 0xa8 | 0x2a | 0xaa | 0x8a => {
                if cdb[1] & !0x18 != 0 || (opcode == 0x8a && cdb[2..6] != [0; 4]) {
                    return Action::Fail(INVALID_FIELD);
                }
                let lba = u32::from_be_bytes(if opcode == 0x8a {
                    cdb[6..10].try_into().unwrap()
                } else {
                    cdb[2..6].try_into().unwrap()
                });
                let blocks = if opcode == 0x28 || opcode == 0x2a {
                    u32::from(u16::from_be_bytes([cdb[7], cdb[8]]))
                } else if opcode == 0x8a {
                    u32::from_be_bytes(cdb[10..14].try_into().unwrap())
                } else {
                    u32::from_be_bytes(cdb[6..10].try_into().unwrap())
                };
                if blocks == 0 {
                    Action::Complete
                } else if u64::from(lba) + u64::from(blocks) > sectors {
                    Action::Fail(INVALID_LBA)
                } else if matches!(opcode, 0x2a | 0xaa | 0x8a) {
                    if writable {
                        Action::Write { lba, blocks }
                    } else {
                        Action::Fail(WRITE_PROTECTED)
                    }
                } else {
                    Action::Read { lba, blocks }
                }
            }
            0x12 | 0x03 | 0x1a | 0x5a | 0x25 | 0x1e | 0x1b | 0x35 => Action::Fail(INVALID_FIELD),
            _ => Action::Fail(INVALID_COMMAND),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(opcode: u8) -> [u8; 31] {
        let mut cbw = [0; 31];
        cbw[..4].copy_from_slice(b"USBC");
        cbw[14] = 10;
        cbw[15] = opcode;
        cbw
    }

    #[test]
    fn protected_capacity_and_reads() {
        let mut data = [0; 64];
        let mut sense = Sense(0, 0);
        let mut cbw = command(0x28);
        cbw[23] = 2;
        let read = Command::parse(&cbw).unwrap();
        assert!(matches!(
            read.action(1, false, &mut sense, &mut data),
            Action::Fail(INVALID_LBA)
        ));
        assert!(matches!(
            read.action(2, false, &mut sense, &mut data),
            Action::Read { lba: 0, blocks: 2 }
        ));
        assert!(matches!(
            Command::parse(&{
                let mut cbw = command(0x2a);
                cbw[23] = 1;
                cbw
            })
            .unwrap()
            .action(2, false, &mut sense, &mut data),
            Action::Fail(WRITE_PROTECTED)
        ));
        assert!(matches!(
            Command::parse(&command(0x25))
                .unwrap()
                .action(2, false, &mut sense, &mut data),
            Action::Reply(8)
        ));
        assert_eq!(&data[..8], &[0, 0, 0, 1, 0, 0, 2, 0]);
    }

    #[test]
    fn malformed_cbw_is_rejected_and_mode_sense_sets_write_protect() {
        let mut cbw = command(0x1a);
        cbw[17] = 0x3f;
        cbw[19] = 4;
        let mut data = [0; 64];
        let mut sense = Sense(0, 0);
        assert!(matches!(
            Command::parse(&cbw)
                .unwrap()
                .action(2, false, &mut sense, &mut data),
            Action::Reply(4)
        ));
        assert_eq!(data[2], 0x80);
        cbw[13] = 2;
        assert!(Command::parse(&cbw).is_none());
        assert!(Command::parse(&cbw[..30]).is_none());
    }

    #[test]
    fn two_luns_and_writable_mode_sense() {
        let mut cbw = command(0x12);
        cbw[13] = 1;
        cbw[19] = 36;
        let mut data = [0; 64];
        let mut sense = Sense(0, 0);
        let cmd = Command::parse(&cbw).unwrap();
        assert_eq!(cmd.lun, 1);
        assert!(matches!(
            cmd.action(0, true, &mut sense, &mut data),
            Action::Reply(36)
        ));
        assert_eq!(&data[16..32], b"Internal Storage");
        cbw[13] = 2;
        assert!(Command::parse(&cbw).is_none());
        cbw = command(0x5a);
        cbw[17] = 0x3f;
        cbw[23] = 8;
        assert!(matches!(
            Command::parse(&cbw)
                .unwrap()
                .action(4, true, &mut sense, &mut data),
            Action::Reply(8)
        ));
        assert_eq!(data[3], 0);
    }

    #[test]
    fn write_bounds_protection_and_medium() {
        let mut cbw = command(0x2a);
        cbw[20] = 3; // LBA
        cbw[23] = 2; // blocks
        let mut data = [0; 64];
        let mut sense = Sense(0, 0);
        let cmd = Command::parse(&cbw).unwrap();
        assert!(matches!(
            cmd.action(5, true, &mut sense, &mut data),
            Action::Write { lba: 3, blocks: 2 }
        ));
        assert!(matches!(
            cmd.action(4, true, &mut sense, &mut data),
            Action::Fail(INVALID_LBA)
        ));
        assert!(matches!(
            cmd.action(5, false, &mut sense, &mut data),
            Action::Fail(WRITE_PROTECTED)
        ));
        assert!(matches!(
            cmd.action(0, true, &mut sense, &mut data),
            Action::Fail(NO_MEDIUM)
        ));
        cbw[16] = 0x80; // protection flags
        assert!(matches!(
            Command::parse(&cbw)
                .unwrap()
                .action(5, true, &mut sense, &mut data),
            Action::Fail(INVALID_FIELD)
        ));
    }

    #[test]
    fn removal_eject_and_sync_are_explicit() {
        let mut data = [0; 64];
        let mut sense = Sense(0, 0);
        let mut cbw = command(0x1e);
        cbw[19] = 1;
        assert!(matches!(
            Command::parse(&cbw)
                .unwrap()
                .action(1, true, &mut sense, &mut data),
            Action::Prevent(true)
        ));
        cbw[19] = 2;
        assert!(matches!(
            Command::parse(&cbw)
                .unwrap()
                .action(1, true, &mut sense, &mut data),
            Action::Fail(INVALID_FIELD)
        ));
        cbw = command(0x1b);
        cbw[19] = 2;
        assert!(matches!(
            Command::parse(&cbw)
                .unwrap()
                .action(1, true, &mut sense, &mut data),
            Action::Eject
        ));
        cbw = command(0x35);
        assert!(matches!(
            Command::parse(&cbw)
                .unwrap()
                .action(1, true, &mut sense, &mut data),
            Action::Sync
        ));
    }

    #[test]
    fn write_16_decodes_wide_address_and_checks_flags() {
        let mut cbw = command(0x8a);
        cbw[14] = 16;
        cbw[24] = 4; // low byte of 64-bit LBA
        cbw[28] = 2; // low byte of block count
        let mut data = [0; 64];
        let mut sense = Sense(0, 0);
        assert!(matches!(
            Command::parse(&cbw)
                .unwrap()
                .action(6, true, &mut sense, &mut data),
            Action::Write { lba: 4, blocks: 2 }
        ));
        cbw[20] = 1; // address exceeds the supported 32-bit range
        assert!(matches!(
            Command::parse(&cbw)
                .unwrap()
                .action(u64::MAX, true, &mut sense, &mut data),
            Action::Fail(INVALID_FIELD)
        ));
        cbw[20] = 0;
        cbw[12] = 1; // reserved CBW flag
        assert!(Command::parse(&cbw).is_none());
    }
}
