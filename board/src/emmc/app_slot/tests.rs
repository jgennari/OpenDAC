use super::super::{
    BLKSIZ, BUSY, BYTCNT, CMD, CMDARG, DONE, EMPTY, FIFO, RCA, RESP0, RINTSTS, START, STATUS,
    TRANSFER, USER_END,
};
use super::*;

#[derive(Clone, Copy, Default)]
enum Transfer {
    #[default]
    Complete,
    Short,
    CrcFault,
    Timeout,
}

#[derive(Default)]
struct Card {
    byte_addressed: bool,
    next: Transfer,
    raw: u32,
    argument: u32,
    block_size: u32,
    byte_count: u32,
    in_flight: bool,
    words: usize,
    data: Option<[u8; 512]>,
    commands: u32,
    now: u32,
    accesses: usize,
}

impl Registers for Card {
    fn read32(&mut self, address: u32) -> u32 {
        self.accesses += 1;
        match address {
            CMD => 0, // The controller has accepted START.
            STATUS if self.in_flight && self.words != 0 => {
                BUSY | ((self.words.min(32) as u32) << 17)
            }
            STATUS => EMPTY,
            RINTSTS => self.raw,
            RESP0 => 0x900, // R1: TRAN and READY_FOR_DATA.
            FIFO => {
                assert!(self.in_flight && self.words != 0);
                let index = if matches!(self.next, Transfer::Short) {
                    127 - self.words
                } else {
                    128 - self.words
                };
                let offset = index * 4;
                let data = self.data.as_ref().unwrap();
                let word = u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
                self.words -= 1;
                if self.words == 0 {
                    self.in_flight = false;
                    self.raw |= match self.next {
                        Transfer::CrcFault => 1 << 7,
                        Transfer::Timeout => 0,
                        _ => TRANSFER,
                    };
                }
                word
            }
            _ => panic!("unexpected register read: {address:#x}"),
        }
    }

    fn write32(&mut self, address: u32, value: u32) {
        self.accesses += 1;
        match address {
            RINTSTS => self.raw &= !value,
            BLKSIZ => self.block_size = value,
            BYTCNT => self.byte_count = value,
            CMDARG => self.argument = value,
            CMD => {
                // The fixture permits only CMD17 with response, CRC and read-data flags.
                assert_eq!(value, START | (1 << 29) | (1 << 13) | 0x340 | 17);
                assert_eq!((self.block_size, self.byte_count), (512, 512));
                let physical = if self.byte_addressed {
                    assert_eq!(self.argument % 512, 0);
                    self.argument / 512
                } else {
                    self.argument
                };
                let sector = match physical {
                    8192 => header(),
                    30719 => [0x5a; 512],
                    _ => panic!("unexpected physical LBA: {physical}"),
                };
                self.data = Some(sector);
                self.commands += 1;
                self.in_flight = true;
                self.words = if matches!(self.next, Transfer::Short) {
                    127
                } else {
                    128
                };
                self.raw = DONE;
            }
            _ => panic!("unexpected register write: {address:#x}"),
        }
    }

    fn now_us(&mut self) -> u32 {
        self.accesses += 1;
        self.now = self.now.wrapping_add(1000);
        self.now
    }
}

fn header() -> [u8; 512] {
    let mut sector = [0; 512];
    sector[..4].copy_from_slice(&[0, 0x20, 1, 1]);
    sector[504..].copy_from_slice(b"RKnanoFW");
    sector
}

fn device(byte_addressed: bool) -> Emmc<Card> {
    Emmc {
        regs: Card {
            byte_addressed,
            ..Card::default()
        },
        sectors: USER_END,
        rca: RCA,
        byte_addressed,
        partition: USER_START,
        active: true,
        diagnostics: None,
    }
}

#[test]
fn reads_only_primary_endpoints_in_both_addressing_modes() {
    assert_eq!(PRIMARY_SECTORS, 22_528);
    for byte_addressed in [false, true] {
        let mut device = device(byte_addressed);
        let mut out = [0; 512];
        let mut slot = PrimarySlot::verify(&mut device, &header(), &mut out).unwrap();
        assert_eq!(out, header());
        assert_eq!(slot.read_sector(PRIMARY_SECTORS - 1, &mut out), Ok(()));
        assert_eq!(out, [0x5a; 512]);

        let accesses = slot.device.regs.accesses;
        for sector in [PRIMARY_SECTORS, 26_624, u32::MAX] {
            assert_eq!(slot.read_sector(sector, &mut out), Err(Error::OutOfBounds));
        }
        assert_eq!(slot.device.regs.accesses, accesses);
        assert_eq!(out, [0x5a; 512]);
    }
}

#[test]
fn rejects_mapping_capacity_and_reference_before_register_access() {
    let mut device = device(false);
    let mut scratch = [0; 512];
    device.active = false;
    assert_eq!(
        PrimarySlot::verify(&mut device, &header(), &mut scratch).err(),
        Some(Error::Inactive)
    );
    device.active = true;
    for start in [0, USER_START - LOADER_OFFSET] {
        device.partition = start;
        assert_eq!(
            PrimarySlot::verify(&mut device, &header(), &mut scratch).err(),
            Some(Error::UnverifiedMapping)
        );
    }
    device.partition = USER_START;
    assert_eq!(
        PrimarySlot::verify(&mut device, &[0; 512], &mut scratch).err(),
        Some(Error::InvalidReference)
    );
    for sectors in [0, 30_719] {
        device.sectors = sectors;
        assert_eq!(
            PrimarySlot::verify(&mut device, &header(), &mut scratch).err(),
            Some(Error::OutOfBounds)
        );
    }
    assert_eq!(device.regs.accesses, 0);
    device.sectors = 30_720;
    assert!(PrimarySlot::verify(&mut device, &header(), &mut scratch).is_ok());
}

#[test]
fn requires_exact_header_and_never_probes_an_alternative_offset() {
    let mut device = device(false);
    let mut expected = header();
    expected[4] = 1;
    assert_eq!(
        PrimarySlot::verify(&mut device, &expected, &mut [0; 512]).err(),
        Some(Error::UnverifiedMapping)
    );
    assert_eq!(device.regs.argument, 8192);
    assert_eq!(device.regs.commands, 1);
}

#[test]
fn failed_data_transfer_disables_reader_without_retry() {
    for next in [Transfer::Short, Transfer::CrcFault, Transfer::Timeout] {
        let mut device = device(false);
        let mut out = [0; 512];
        let mut slot = PrimarySlot::verify(&mut device, &header(), &mut out).unwrap();
        slot.device.regs.next = next;
        assert_eq!(
            slot.read_sector(PRIMARY_SECTORS - 1, &mut out),
            Err(Error::Transfer)
        );
        let accesses = slot.device.regs.accesses;
        assert_eq!(slot.read_sector(0, &mut out), Err(Error::Inactive));
        assert_eq!(slot.device.regs.accesses, accesses);
    }
}
