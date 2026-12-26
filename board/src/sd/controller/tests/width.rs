use super::*;
use crate::sd::width::model_recover_one_bit;

const RCA: u32 = 0xabcd_0000;
const LBA: u64 = 0;
const DATA_CRC: u32 = 1 << 7;
const SWITCH_ERROR: u32 = 1 << 7;
const IDENTIFY: &[u32] = &[0, 8, 55, 41, 55, 41, 2, 3, 9, 7, 13];

#[derive(Clone, Copy, Debug, Default)]
enum Fault {
    #[default]
    None,
    MissingAppCmd(usize),
    RejectedSwitch,
    SwitchTimeout,
    ScrCrc,
    SectorCrc,
    ScrLength(usize),
    MissingDto,
    DataBusy,
    RemovalEdge,
    SectorMismatch,
    UniformSector,
    LostCtype,
    LostReset,
    LostGate,
}

struct WidthRegisters {
    base: Fake,
    fault: Fault,
    scr: [u8; 8],
    scr_words: usize,
    scr_active: bool,
    app_prefixes: usize,
    app_pending: bool,
    identified: bool,
    switch_response_read: bool,
    switch_in_flight: bool,
    card_four_bit: bool,
    reads: usize,
    fault_read: usize,
    ctype: u32,
    argument: u32,
    block_size: u32,
    byte_count: u32,
    mux_a: u32,
    mux_b: u32,
}

impl WidthRegisters {
    fn new(fault: Fault) -> Self {
        Self {
            base: Fake {
                length: 128,
                words: 128,
                ..Fake::default()
            },
            fault,
            scr: [0x02, 0x85, 0x80, 0x43, 0x21, 0x65, 0x87, 0xa9],
            scr_words: 0,
            scr_active: false,
            app_prefixes: 0,
            app_pending: false,
            identified: false,
            switch_response_read: false,
            switch_in_flight: false,
            card_four_bit: false,
            reads: 0,
            fault_read: 2,
            ctype: 0,
            argument: 0,
            block_size: 0,
            byte_count: 0,
            // Preserve neighboring audio fields and the GPIO1B3 eMMC mux.
            mux_a: 0x0155,
            mux_b: 0x00c0,
        }
    }

    fn scr_length(&self) -> usize {
        match self.fault {
            Fault::ScrLength(words) => words,
            _ => 2,
        }
    }

    fn command(&mut self, value: u32) -> bool {
        let cmd = value & 63;
        if self.identified && cmd == 55 {
            assert_eq!(self.argument, RCA);
            assert_eq!(self.ctype, u32::from(self.card_four_bit));
            self.app_prefixes += 1;
            self.app_pending =
                !matches!(self.fault, Fault::MissingAppCmd(n) if n == self.app_prefixes);
            self.base.resp = [if self.app_pending { 0x920 } else { 0x900 }, 0, 0, 0];
            self.base.raw |= COMMAND_DONE;
            return true;
        }
        if matches!(cmd, 51 | 6) {
            assert!(self.identified && self.app_pending);
            assert_eq!(self.ctype, u32::from(self.card_four_bit));
            self.app_pending = false;
            self.base.resp = [0x900, 0, 0, 0];
            if cmd == 51 {
                assert_eq!(value, 0xa000_2373);
                assert_eq!(self.argument, 0);
                assert_eq!((self.block_size, self.byte_count), (8, 8));
                self.scr_words = 0;
                self.scr_active = true;
            } else {
                assert_eq!(value, 0xa000_2146);
                assert_eq!(self.argument, if self.card_four_bit { 0 } else { 2 });
                self.switch_response_read = false;
                assert!(!self.scr_active, "SCR must complete before switching");
                if matches!(self.fault, Fault::RejectedSwitch) {
                    self.base.resp[0] |= SWITCH_ERROR;
                } else {
                    // The card may switch even if the host never sees a reply.
                    self.card_four_bit = self.argument == 2;
                    self.switch_in_flight = true;
                    if matches!(self.fault, Fault::SwitchTimeout) {
                        self.base.accepted = value;
                        return true;
                    }
                }
            }
            self.base.raw |= COMMAND_DONE;
            return true;
        }

        match cmd {
            0 => {
                assert!(!self.card_four_bit);
                assert_eq!(self.ctype, 0);
            }
            55 => assert_eq!(self.argument, 0),
            13 => self.identified = true,
            17 => {
                self.reads += 1;
                if self.reads == self.fault_read && matches!(self.fault, Fault::SectorCrc) {
                    self.base.fault = DATA_CRC;
                }
                assert_eq!(self.card_four_bit, self.ctype == 1);
                assert_eq!(self.argument, LBA as u32);
                assert_eq!((self.block_size, self.byte_count), (512, 512));
            }
            _ => (),
        }
        false
    }
}

impl Registers for WidthRegisters {
    fn read32(&mut self, address: u32) -> u32 {
        match address {
            CTYPE => self.ctype,
            RESP0 if self.switch_in_flight => {
                assert!(!matches!(self.fault, Fault::SwitchTimeout));
                self.switch_response_read = true;
                self.base.read32(address)
            }
            STATUS if self.scr_active => {
                let remaining = self.scr_length() - self.scr_words;
                if remaining == 0 {
                    FIFO_EMPTY
                        | if matches!(self.fault, Fault::DataBusy) {
                            DATA_FSM_BUSY
                        } else {
                            0
                        }
                } else {
                    (remaining as u32) << 17
                }
            }
            FIFO if self.scr_active => {
                let word = self.scr_words;
                self.scr_words += 1;
                if self.scr_words == self.scr_length() {
                    if !matches!(self.fault, Fault::MissingDto) {
                        self.base.raw |= TRANSFER_OVER;
                    }
                    if matches!(self.fault, Fault::ScrCrc) {
                        self.base.raw |= DATA_CRC;
                    }
                    if matches!(self.fault, Fault::RemovalEdge) {
                        self.base.detect_edge = true;
                    }
                }
                self.scr
                    .get(word * 4..word * 4 + 4)
                    .map_or(0, |bytes| u32::from_le_bytes(bytes.try_into().unwrap()))
            }
            FIFO if matches!(self.fault, Fault::UniformSector) => {
                self.base.read32(address);
                0x1234_5678
            }
            FIFO if self.reads == self.fault_read
                && self.base.words == 0
                && matches!(self.fault, Fault::SectorMismatch) =>
            {
                self.base.read32(address) ^ 1
            }
            _ => self.base.read32(address),
        }
    }

    fn write32(&mut self, address: u32, value: u32) {
        match address {
            CMDARG => self.argument = value,
            BLKSIZ => self.block_size = value,
            BYTCNT => self.byte_count = value,
            CTYPE => {
                if self.identified {
                    assert!(self.switch_response_read);
                    assert_eq!(value, u32::from(self.card_four_bit));
                    self.switch_in_flight = false;
                }
                if !self.identified || !matches!(self.fault, Fault::LostCtype) {
                    self.ctype = value;
                }
            }
            RESET if value & 2 != 0 && self.identified => {
                self.base.lose_reset = matches!(self.fault, Fault::LostReset);
                self.base.lose_gate = matches!(self.fault, Fault::LostGate);
                self.base.accepted = 0;
                self.scr_active = false;
                self.switch_in_flight = false;
                self.switch_response_read = false;
            }
            RINTSTS if self.scr_active && value & TRANSFER_OVER != 0 => self.scr_active = false,
            _ => (),
        }
        let mux = match address {
            a if a == GRF + 0x20 => Some(&mut self.mux_a),
            a if a == GRF + 0x24 => Some(&mut self.mux_b),
            _ => None,
        };
        if let Some(mux) = mux {
            let mask = value >> 16;
            *mux = (*mux & !mask) | (value & mask);
        }
        if address == CMD && value != UPDATE_CLOCK && self.command(value) {
            self.base.writes.push((address, value));
        } else {
            self.base.write32(address, value);
        }
    }

    fn now_us(&mut self) -> u32 {
        self.base.now_us()
    }
}

type WidthCard = OwnedCard<Controller<WidthRegisters>>;

fn prepared(fake: WidthRegisters) -> WidthCard {
    let mut ctl = Controller::new(fake);
    ctl.prepare().unwrap();
    OwnedCard::init_owned(ctl, NATIVE_LIMITS)
        .map_err(|(error, _)| error)
        .unwrap()
}

fn writes(card: &WidthCard) -> &[(u32, u32)] {
    &card.host.regs.base.writes
}

fn command_indexes(log: &[(u32, u32)]) -> Vec<u32> {
    log.iter()
        .filter(|&&(reg, value)| reg == CMD && value != UPDATE_CLOCK)
        .map(|&(_, value)| value & 63)
        .collect()
}

fn reference_sector() -> [u8; 512] {
    let mut sector = [0; 512];
    for (i, bytes) in sector.chunks_exact_mut(4).enumerate() {
        bytes.copy_from_slice(&(i as u32).to_le_bytes());
    }
    sector
}

#[test]
fn production_init_stays_one_bit_and_preserves_adjacent_mux_fields() {
    let mut card = prepared(WidthRegisters::new(Fault::None));
    assert_eq!(command_indexes(writes(&card)), IDENTIFY);
    let regs = &card.host.regs;
    assert_eq!(regs.mux_a, 0x5555);
    assert_eq!(regs.mux_b, 0x00d5);
    card.read_sector(LBA, &mut [0; 512]).unwrap();
    card.write_sector(LBA, &[0; 512]).unwrap();
    let log = writes(&card);
    assert_eq!(
        log.iter()
            .filter(|&&(reg, _)| reg == CTYPE)
            .copied()
            .collect::<Vec<_>>(),
        [(CTYPE, 0)]
    );
    let lengths: Vec<_> = log
        .iter()
        .filter(|&&(reg, _)| matches!(reg, BLKSIZ | BYTCNT))
        .copied()
        .collect();
    assert_eq!(
        lengths,
        [(BLKSIZ, 512), (BYTCNT, 512), (BLKSIZ, 512), (BYTCNT, 512)]
    );
}

#[test]
fn probe_reads_scr_then_switches_card_before_host_without_clock_changes() {
    let mut card = prepared(WidthRegisters::new(Fault::None));
    #[cfg(feature = "audio-engine-output-irq")]
    card.host.start_fast_stream().unwrap();
    let start = writes(&card).len();
    assert_eq!(card.enable_wide(), Ok(true));
    let log = &writes(&card)[start..];
    assert_eq!(command_indexes(log), [55, 51, 17, 55, 6, 17]);
    assert_eq!(
        log.iter()
            .filter(|&&(reg, _)| reg == CMDARG)
            .map(|&(_, value)| value)
            .collect::<Vec<_>>(),
        [RCA, 0, 0, RCA, 2, 0]
    );
    assert!(
        !log.iter()
            .any(|&(reg, _)| matches!(reg, CLKDIV | CLOCK_SELECT | CLKENA))
    );
    let switch = log
        .iter()
        .position(|&(reg, value)| reg == CMD && value & 63 == 6)
        .unwrap();
    assert_eq!(
        log[switch + 1..switch + 3],
        [(RINTSTS, COMMAND_DONE), (CTYPE, 1)]
    );

    let start = writes(&card).len();
    assert_eq!(card.restore_narrow(), Ok(()));
    let log = &writes(&card)[start..];
    assert_eq!(command_indexes(log), [17, 55, 6, 17]);
    assert_eq!(
        log.iter()
            .filter(|&&(reg, _)| reg == CMDARG)
            .map(|&(_, value)| value)
            .collect::<Vec<_>>(),
        [0, RCA, 0, 0]
    );
    assert_eq!(card.host.regs.ctype, 0);
    assert!(!card.host.regs.card_four_bit);
    #[cfg(feature = "audio-engine-output-irq")]
    assert_eq!(card.host.regs.base.divider, 0);
}

#[test]
fn valid_one_bit_scr_leaves_session_readable_without_switching() {
    let mut fake = WidthRegisters::new(Fault::None);
    fake.scr[1] &= !4;
    let mut card = prepared(fake);
    let start = writes(&card).len();
    assert_eq!(card.enable_wide(), Ok(false));
    assert_eq!(command_indexes(&writes(&card)[start..]), [55, 51]);
    assert_eq!(card.host.regs.ctype, 0);
    let mut out = [0; 512];
    card.read_sector(LBA, &mut out).unwrap();
    assert_eq!(out, reference_sector());
}

fn failed_probe(
    fault: Fault,
    error: Error,
    expected_commands: &[u32],
) -> Controller<WidthRegisters> {
    let mut card = prepared(WidthRegisters::new(fault));
    let start = writes(&card).len();
    assert_eq!(card.enable_wide(), Err(error));
    assert_eq!(command_indexes(&writes(&card)[start..]), expected_commands);
    let count = writes(&card).len();
    let mut out = [0xee; 512];
    assert_eq!(card.cache_id(), None);
    assert_eq!(card.read_sector(LBA, &mut out), Err(Error::Invalidated));
    assert_eq!(out, [0xee; 512]);
    assert_eq!(writes(&card).len(), count);
    card.into_host()
}

fn simulated_card_reset(ctl: &mut Controller<WidthRegisters>) -> Result<(), Error> {
    assert_eq!(ctl.regs.base.reset, 2);
    assert_eq!(ctl.regs.base.card_gate, 0x100);
    ctl.regs.card_four_bit = false;
    ctl.regs.identified = false;
    ctl.regs.app_pending = false;
    ctl.regs.base.tries = 0;
    ctl.regs.fault = Fault::None;
    Ok(())
}

#[test]
fn probe_faults_retire_then_require_fresh_one_bit_identification_and_match() {
    use Fault::*;
    let missing_app = Error::BadResponse(Command::AppSelected(0xabcd));
    for (fault, error, commands) in [
        (MissingAppCmd(1), missing_app, &[55][..]),
        (
            MissingAppCmd(2),
            Error::BadResponse(Command::AppSelected(0xabcd)),
            &[55, 51, 17, 55],
        ),
        (
            RejectedSwitch,
            Error::CardStatus(0x900 | SWITCH_ERROR),
            &[55, 51, 17, 55, 6],
        ),
        (
            SwitchTimeout,
            Error::Timeout(Phase::Response),
            &[55, 51, 17, 55, 6],
        ),
        (ScrCrc, Error::Controller(DATA_CRC), &[55, 51]),
        (ScrLength(1), Error::BadLength, &[55, 51]),
        (ScrLength(3), Error::BadLength, &[55, 51]),
        (MissingDto, Error::Timeout(Phase::Data), &[55, 51]),
        (DataBusy, Error::Timeout(Phase::Data), &[55, 51]),
        (RemovalEdge, Error::Removed, &[55, 51]),
        (UniformSector, Error::WidthValidation, &[55, 51, 17]),
        (LostCtype, Error::Invalidated, &[55, 51, 17, 55, 6]),
        (
            SectorMismatch,
            Error::WidthValidation,
            &[55, 51, 17, 55, 6, 17],
        ),
    ] {
        let mut ctl = failed_probe(fault, error, commands);
        assert!(!ctl.retirement_failed(), "{fault:?}");
        assert_eq!(
            ctl.regs.ctype,
            u32::from(matches!(fault, SectorMismatch)),
            "{fault:?}"
        );
        assert_eq!(
            ctl.regs.card_four_bit,
            matches!(fault, SwitchTimeout | SectorMismatch | LostCtype)
        );
        if matches!(fault, RemovalEdge) {
            assert!(!ctl.regs.base.absent);
            assert!(ctl.regs.base.detect_edge);
            assert_eq!(ctl.prepare_same_card(), Err(Error::Removed));
        }
        let start = ctl.regs.base.writes.len();
        let card = model_recover_one_bit(
            ctl,
            simulated_card_reset,
            NATIVE_LIMITS,
            LBA,
            &reference_sector(),
        )
        .unwrap();
        assert_eq!(card.host.regs.ctype, 0);
        assert!(!card.host.regs.base.detect_edge);
        let recovery = &writes(&card)[start..];
        assert_eq!(command_indexes(recovery), [IDENTIFY, &[17]].concat());
        assert_eq!(
            recovery
                .iter()
                .filter(|&&(reg, _)| reg == CTYPE)
                .copied()
                .collect::<Vec<_>>(),
            [(CTYPE, 0)]
        );
    }
}

#[test]
fn failed_retirement_blocks_recovery_before_card_reset_or_prepare() {
    for fault in [Fault::LostReset, Fault::LostGate] {
        let mut card = prepared(WidthRegisters::new(fault));
        card.enable_wide().unwrap();
        card.invalidate();
        let ctl = card.into_host();
        assert!(ctl.retirement_failed());
        assert!(matches!(
            model_recover_one_bit(
                ctl,
                |_| panic!("unverified retirement"),
                NATIVE_LIMITS,
                LBA,
                &reference_sector()
            ),
            Err(Error::Invalidated)
        ));
    }
}

#[test]
fn controller_retirement_without_card_reset_evidence_cannot_recover() {
    let ctl = failed_probe(
        Fault::SwitchTimeout,
        Error::Timeout(Phase::Response),
        &[55, 51, 17, 55, 6],
    );
    assert!(matches!(
        model_recover_one_bit(
            ctl,
            |ctl| {
                assert!(ctl.regs.card_four_bit);
                Err(Error::Invalidated)
            },
            NATIVE_LIMITS,
            LBA,
            &reference_sector()
        ),
        Err(Error::Invalidated)
    ));
}

#[test]
fn recovery_does_not_return_a_card_if_the_known_sector_still_disagrees() {
    let ctl = failed_probe(
        Fault::SectorMismatch,
        Error::WidthValidation,
        &[55, 51, 17, 55, 6, 17],
    );
    assert!(matches!(
        model_recover_one_bit(ctl, simulated_card_reset, NATIVE_LIMITS, LBA, &[0xee; 512]),
        Err(Error::WidthValidation)
    ));
}

#[test]
fn restore_failure_invalidates_without_retrying_or_issuing_more_commands() {
    use Fault::*;
    for (fault, error, commands, ctype, card_four_bit) in [
        (
            RejectedSwitch,
            Error::CardStatus(0x900 | SWITCH_ERROR),
            &[17, 55, 6][..],
            1,
            true,
        ),
        (
            SwitchTimeout,
            Error::Timeout(Phase::Response),
            &[17, 55, 6],
            1,
            false,
        ),
        (LostCtype, Error::Invalidated, &[17, 55, 6], 1, false),
        (
            SectorMismatch,
            Error::WidthValidation,
            &[17, 55, 6, 17],
            0,
            false,
        ),
        (
            SectorCrc,
            Error::Controller(DATA_CRC),
            &[17, 55, 6, 17],
            0,
            false,
        ),
    ] {
        let mut card = prepared(WidthRegisters::new(None));
        assert_eq!(card.enable_wide(), Ok(true));
        card.host.regs.fault = fault;
        card.host.regs.fault_read = 4;
        let start = writes(&card).len();
        assert_eq!(card.restore_narrow(), Err(error), "{fault:?}");
        assert_eq!(command_indexes(&writes(&card)[start..]), commands);
        assert_eq!(card.host.regs.ctype, ctype);
        assert_eq!(card.host.regs.card_four_bit, card_four_bit);
        let count = writes(&card).len();
        assert_eq!(card.restore_narrow(), Err(Error::Invalidated));
        assert_eq!(card.read_sector(0, &mut [0; 512]), Err(Error::Invalidated));
        assert_eq!(writes(&card).len(), count);
    }
}
