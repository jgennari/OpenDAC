use super::*;
use crate::fat::BlockDevice;
use crate::sd::OwnedCard;
use core::cell::Cell;
extern crate std;
use std::vec::Vec;

#[derive(Default)]
struct Fake {
    writes: Vec<(u32, u32)>,
    now: u32,
    absent: bool,
    detect_edge: bool,
    stuck: bool,
    accepted: u32,
    raw: u32,
    resp: [u32; 4],
    words: u32,
    length: u32,
    fault: u32,
    tries: u32,
    fifo_since_tick: usize,
    max_fifo_per_tick: usize,
    wide_fifo: bool,
    tick_us: Option<u32>,
    refill_delay_us: u32,
    drained_at: u32,
    remove_at: Option<u32>,
    reset: u32,
    card_gate: u32,
    divider: u32,
    lose_divider: bool,
    lose_reset: bool,
    lose_gate: bool,
    bootstrap_samples: Cell<u32>,
    bootstrap_busy_through: u32,
    remove_during_bootstrap: bool,
    written: Vec<u32>,
    write_fault: u32,
    write_stall: bool,
    remove_on_write: Option<usize>,
    protected: bool,
    bad_write_status: bool,
    early_write_done: bool,
    write_words: usize,
    multi_active: bool,
    stop_busy_reads: u32,
    stop_busy_stall: bool,
    stop_status: u32,
    remove_on_stop: bool,
    full_at: Option<usize>,
}

impl Registers for Fake {
    fn read32(&mut self, addr: u32) -> u32 {
        if addr == STATUS && self.bootstrap_busy_through != 0 {
            let sample = self.bootstrap_samples.get() + 1;
            self.bootstrap_samples.set(sample);
            if (2..=self.bootstrap_busy_through).contains(&sample) {
                return DATA_BUSY | FIFO_EMPTY;
            }
        }
        match addr {
            RESET => self.reset,
            CARD_GATE => self.card_gate,
            CLKDIV => self.divider,
            GPIO_LEVEL if self.absent => DETECT,
            GPIO_RAW
                if self.detect_edge
                    || self.remove_during_bootstrap && self.bootstrap_samples.get() >= 2 =>
            {
                DETECT
            }
            CMD => self.accepted,
            RINTSTS => self.raw,
            STATUS if self.full_at == Some(self.written.len()) => {
                self.full_at = None;
                FIFO_FULL
            }
            STATUS if self.stop_busy_reads != 0 => {
                self.stop_busy_reads = self.stop_busy_reads.saturating_sub(1);
                FIFO_EMPTY | DATA_BUSY
            }
            STATUS if self.words == self.length => {
                FIFO_EMPTY | if self.multi_active { DATA_FSM_BUSY } else { 0 }
            }
            STATUS
                if self.words != 0
                    && self.words.is_multiple_of(16)
                    && self.now.wrapping_sub(self.drained_at) < self.refill_delay_us =>
            {
                FIFO_EMPTY
            }
            STATUS => (self.length - self.words).min(if self.wide_fifo { 32 } else { 16 }) << 17,
            FIFO => {
                assert!(self.words < self.length);
                let word = self.words;
                self.words += 1;
                self.drained_at = self.now;
                self.fifo_since_tick += 1;
                self.max_fifo_per_tick = self.max_fifo_per_tick.max(self.fifo_since_tick);
                if self.remove_at == Some(self.words) {
                    self.detect_edge = true;
                }
                if self.words == self.length {
                    self.raw |= TRANSFER_OVER | self.fault;
                }
                word
            }
            reg if (RESP0..RESP0 + 16).contains(&reg) => self.resp[((reg - RESP0) / 4) as usize],
            _ => 0,
        }
    }

    fn write32(&mut self, addr: u32, value: u32) {
        self.writes.push((addr, value));
        match addr {
            RESET if !self.lose_reset => self.reset = value & 2,
            CTRL if value == RESET_ALL => self.words = self.length,
            CARD_GATE if !self.lose_gate => self.card_gate = value & 0x100,
            CLKDIV if !self.lose_divider => self.divider = value,
            GPIO_EOI => self.detect_edge = false,
            RINTSTS => self.raw &= !value,
            FIFO => {
                self.written.push(value);
                if self.remove_on_write == Some(self.written.len()) {
                    self.detect_edge = true;
                }
                if self.written.len() == self.write_words && !self.write_stall {
                    self.raw |= TRANSFER_OVER | self.write_fault;
                }
            }
            BYTCNT => self.write_words = value as usize / 4,
            CMD if self.stuck => self.accepted = value,
            CMD if value != UPDATE_CLOCK => {
                self.raw |= COMMAND_DONE;
                self.resp = match value & 63 {
                    0 => [0; 4],
                    8 => [0x1aa, 0, 0, 0],
                    55 => [1 << 5, 0, 0, 0],
                    41 => {
                        self.tries += 1;
                        [
                            if self.tries == 1 {
                                0x00ff_8000
                            } else {
                                0xc0ff_8000
                            },
                            0,
                            0,
                            0,
                        ]
                    }
                    2 => [1, 2, 3, 4],
                    3 => [0xabcd_0000, 0, 0, 0],
                    9 => [
                        if self.protected { 0x1000 } else { 0 },
                        0x2345_0000,
                        0x5b59_0001,
                        0x400e_0000,
                    ],
                    7 | 13 => {
                        assert!(!self.multi_active);
                        assert_eq!(self.stop_busy_reads, 0);
                        let status = if self.bad_write_status
                            && value & 63 == 13
                            && !self.written.is_empty()
                        {
                            0x700
                        } else {
                            0x900
                        };
                        [status, 0, 0, 0]
                    }
                    12 => {
                        assert!(self.multi_active);
                        assert_eq!(value, 0xa000_414c);
                        self.multi_active = false;
                        self.stop_busy_reads = if self.stop_busy_stall { u32::MAX } else { 3 };
                        if self.remove_on_stop {
                            self.detect_edge = true;
                        }
                        [self.stop_status, 0, 0, 0]
                    }
                    17 | 18 => {
                        self.multi_active = value & 63 == 18;
                        self.words = 0;
                        if self.refill_delay_us == 0 {
                            self.raw |= TRANSFER_OVER;
                        }
                        [0x900, 0, 0, 0]
                    }
                    24 | 25 => {
                        self.multi_active = value & 63 == 25;
                        self.written.clear();
                        if self.early_write_done {
                            self.raw |= TRANSFER_OVER;
                        }
                        [0x900, 0, 0, 0]
                    }
                    _ => panic!("unexpected command {value:#x}"),
                };
            }
            _ => {}
        }
    }

    fn now_us(&mut self) -> u32 {
        self.fifo_since_tick = 0;
        self.now = self.now.wrapping_add(self.tick_us.unwrap_or(100));
        self.now
    }
}

fn ready(length: u32, fault: u32) -> OwnedCard<Controller<Fake>> {
    let mut ctl = Controller::new(Fake {
        now: u32::MAX - 20_000,
        length,
        words: length,
        fault,
        ..Fake::default()
    });
    ctl.prepare().unwrap();
    OwnedCard::init_owned(ctl, NATIVE_LIMITS)
        .map_err(|(err, _)| err)
        .unwrap()
}

#[test]
fn cache_identifies_card_and_writes_only_before_streaming() {
    let mut card = crate::sd::StreamingCard::new(ready(128, 0));
    assert_eq!(card.cache_id(), Some([1, 2, 3, 4]));
    assert!(card.cache_write(42, &[0x55; 512]));
    card.enable_streaming();
    let count = card.card.host.regs.writes.len();
    assert!(!card.cache_write(43, &[0; 512]));
    assert_eq!(card.card.host.regs.writes.len(), count);
}

#[test]
fn failed_cache_write_invalidates_identity() {
    let mut card = ready(128, 0);
    card.host.regs.bad_write_status = true;
    assert!(!card.cache_write(42, &[0; 512]));
    assert_eq!(card.cache_id(), None);
}

#[test]
fn writes_sector_and_checks_status() {
    let mut card = ready(128, 0);
    let data = core::array::from_fn(|i| i as u8);
    card.write_sector(123, &data).unwrap();
    let ctl = card.into_host();
    assert!(ctl.regs.writes.windows(4).any(|w| w
        == [
            (BLKSIZ, 512),
            (BYTCNT, 512),
            (CMDARG, 123),
            (CMD, Command::Write(123).word()),
        ]));
    assert_eq!(ctl.regs.written.len(), 128);
    for (chunk, word) in data.chunks_exact(4).zip(&ctl.regs.written) {
        assert_eq!(chunk, word.to_le_bytes());
    }
    assert!(
        ctl.regs
            .writes
            .iter()
            .any(|&(reg, value)| reg == CMD && value == Command::Status(0xabcd).word())
    );
}

#[test]
fn write_fault_and_timeout_invalidate_card() {
    let mut card = ready(128, 0);
    card.host.regs.write_fault = 1 << 7;
    assert_eq!(
        card.write_sector(1, &[0; 512]),
        Err(Error::Controller(1 << 7))
    );
    assert_eq!(card.write_sector(1, &[0; 512]), Err(Error::Invalidated));

    let mut card = ready(128, 0);
    card.host.regs.write_stall = true;
    assert_eq!(
        card.write_sector(1, &[0; 512]),
        Err(Error::Timeout(Phase::Data))
    );
}

#[test]
fn write_rejects_protection_removal_and_bad_completion() {
    let mut host = ready(128, 0).into_host();
    host.regs.protected = true;
    let mut card = OwnedCard::init_owned(host, NATIVE_LIMITS)
        .map_err(|(error, _)| error)
        .unwrap();
    assert_eq!(card.write_sector(1, &[0; 512]), Err(Error::WriteProtected));
    assert!(card.host.regs.written.is_empty());

    let mut card = ready(128, 0);
    card.host.regs.remove_on_write = Some(1);
    assert_eq!(card.write_sector(1, &[0; 512]), Err(Error::Removed));

    let mut card = ready(128, 0);
    card.host.regs.early_write_done = true;
    assert_eq!(card.write_sector(1, &[0; 512]), Err(Error::BadLength));

    let mut card = ready(128, 0);
    card.host.regs.bad_write_status = true;
    assert_eq!(
        card.write_sector(1, &[0; 512]),
        Err(Error::CardStatus(0x700))
    );
}

#[test]
fn drains_a_full_sector_even_with_early_dto() {
    let mut card = ready(128, 0);
    let mut out = [0xff; 512];
    card.read_sector(123, &mut out).unwrap();
    for (i, bytes) in out.chunks_exact(4).enumerate() {
        assert_eq!(bytes, (i as u32).to_le_bytes());
    }
    let mut ctl = card.into_host();
    assert_eq!(ctl.regs.tries, 2);
    assert_eq!(
        ctl.regs.max_fifo_per_tick,
        if cfg!(feature = "player") { 16 } else { 1 }
    );
    assert!(ctl.regs.writes.windows(4).any(|w| {
        w == [
            (BLKSIZ, 512),
            (BYTCNT, 512),
            (CMDARG, 123),
            (CMD, 0xa000_2351),
        ]
    }));
    assert!(!ctl.regs.writes.iter().any(|(addr, _)| *addr == FIFO));
    ctl.power_off();
    assert!(ctl.regs.writes.ends_with(&[
        (INTMASK, 0),
        (PWREN, 0),
        (RESET, 0x0002_0002),
        (CARD_GATE, 0x0100_0100),
    ]));
}

#[test]
fn clock_updates_bracket_identification_before_sector_reads() {
    let mut card = ready(128, 0);
    card.read_sector(123, &mut [0; 512]).unwrap();
    let ctl = card.into_host();
    let (selector, identify_divider) = if cfg!(feature = "player") {
        (0x009f_0080, 30)
    } else {
        (0x009f_0082, 10)
    };
    let clock_and_commands: Vec<_> = ctl
        .regs
        .writes
        .into_iter()
        .filter(|(addr, _)| matches!(*addr, CLOCK_SELECT | CLKDIV | CLKENA | CMD))
        .collect();
    let identify = [
        (CLOCK_SELECT, selector),
        (CLKENA, 0),
        (CMD, UPDATE_CLOCK),
        (CLKDIV, identify_divider),
        (CMD, UPDATE_CLOCK),
        (CLKENA, 1),
        (CMD, UPDATE_CLOCK),
        (CMD, 0xa000_8100),
    ];
    assert!(clock_and_commands.starts_with(&identify));
    assert!(clock_and_commands.ends_with(&[
        (CMD, 0xa000_214d),
        (CLKENA, 0),
        (CMD, UPDATE_CLOCK),
        (CLKDIV, 1),
        (CMD, UPDATE_CLOCK),
        (CLKENA, 1),
        (CMD, UPDATE_CLOCK),
        (CMD, 0xa000_2351),
    ]));
}

#[cfg(feature = "audio-engine-output-irq")]
#[test]
fn native_stream_uses_bypass_and_drains_bounded_bursts() {
    let mut host = ready(128, 0).into_host();
    host.require_checked_retirement();
    host.regs.wide_fifo = true;
    let mut card = OwnedCard::init_owned(host, NATIVE_LIMITS)
        .map_err(|(error, _)| error)
        .unwrap();
    let mut out = [0xff; 512];
    card.read_sector(123, &mut out).unwrap();

    let mut card = crate::sd::StreamingCard::new(card);
    card.start_native_streaming().unwrap();
    card.card.host.regs.tick_us = Some(10);
    out.fill(0xff);
    let mut polls = 0;
    loop {
        polls += 1;
        match card.read_sector(123, &mut out) {
            Ok(()) => break,
            Err(crate::sd::StreamingError::Pending) => assert_eq!(out, [0xff; 512]),
            other => panic!("unexpected read outcome {other:?}"),
        }
        assert!(polls < 8);
    }
    assert_eq!(polls, 4);
    for (i, bytes) in out.chunks_exact(4).enumerate() {
        assert_eq!(bytes, (i as u32).to_le_bytes());
    }
    let mut host = card.shutdown();
    assert_eq!(host.regs.max_fifo_per_tick, 32);
    assert!(host.regs.writes.windows(7).any(|window| window
        == [
            (CLKENA, 0),
            (CMD, UPDATE_CLOCK),
            (CLKDIV, 0),
            (CMD, UPDATE_CLOCK),
            (CLKENA, 1),
            (CMD, UPDATE_CLOCK),
            (
                RINTSTS,
                COMMAND_DONE | TRANSFER_OVER | RX_REQUEST | TX_REQUEST
            ),
        ]));

    host.power_off_checked().unwrap();
    let remount_at = host.regs.writes.len();
    host.prepare_same_card().unwrap();
    let mut card = OwnedCard::init_owned(host, NATIVE_LIMITS)
        .map_err(|(error, _)| error)
        .unwrap();
    let mut remounted = [0; 512];
    card.read_sector(123, &mut remounted).unwrap();
    assert_eq!(remounted, out);
    let host = card.into_host();
    assert_eq!(host.regs.divider, 1);
    assert!(!host.fast_stream);
    assert!(
        host.regs.writes[remount_at..]
            .iter()
            .all(|&(reg, _)| reg != GPIO_EOI)
    );
}

#[cfg(feature = "audio-engine-output-irq")]
#[test]
fn native_data_slice_yields_partial_progress_across_timer_wrap() {
    let mut host = ready(128, 0).into_host();
    host.start_fast_stream().unwrap();
    host.regs.now = u32::MAX - 30;
    host.regs.tick_us = Some(20);
    host.start(Command::Read(123)).unwrap();
    assert_eq!(
        host.poll_response(),
        Ok(Poll::Ready(Response::Short(0x900)))
    );

    let mut out = [0xff; 512];
    assert_eq!(host.poll_data_into(&mut out), Ok(Poll::Ready(192)));
    assert_eq!(&out[188..196], &[47, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
    assert_eq!(host.regs.words, 48);
}

#[cfg(feature = "audio-engine-output-irq")]
#[test]
fn native_data_polls_refills_until_the_slice_or_iteration_limit() {
    for (tick_us, expected) in [(1, 256), (0, 64)] {
        let mut host = ready(128, 0).into_host();
        host.start_fast_stream().unwrap();
        host.regs.tick_us = Some(tick_us);
        host.regs.refill_delay_us = 25;
        host.start(Command::Read(123)).unwrap();
        assert_eq!(
            host.poll_response(),
            Ok(Poll::Ready(Response::Short(0x900)))
        );
        let mut out = [0xff; 512];
        assert_eq!(host.poll_data_into(&mut out), Ok(Poll::Ready(expected)));
        assert_eq!(out[expected], 0xff);
    }
}

#[cfg(feature = "audio-engine-output-irq")]
#[test]
fn native_stream_retires_card_if_bypass_write_does_not_take() {
    let mut host = ready(128, 0).into_host();
    host.require_checked_retirement();
    host.regs.lose_divider = true;
    let card = OwnedCard::init_owned(host, NATIVE_LIMITS)
        .map_err(|(error, _)| error)
        .unwrap();
    let mut card = crate::sd::StreamingCard::new(card);
    assert_eq!(card.start_native_streaming(), Err(Error::Invalidated));
    assert_eq!(card.sectors(), 0);
    let mut host = card.shutdown();
    assert_eq!(host.power_off_checked(), Ok(()));
}

#[test]
fn absence_skips_sd_bank_and_stuck_update_is_bounded() {
    let mut absent = Controller::new(Fake {
        absent: true,
        ..Fake::default()
    });
    assert_eq!(absent.prepare(), Err(Error::Removed));
    assert!(
        !absent
            .regs
            .writes
            .iter()
            .any(|(addr, _)| (SD..=FIFO).contains(addr))
    );
    let mut stuck = Controller::new(Fake {
        stuck: true,
        ..Fake::default()
    });
    assert_eq!(stuck.prepare(), Err(Error::Timeout(Phase::Idle)));
    assert!(!stuck.powered);
}

#[test]
fn latched_removal_and_bad_transfers_invalidate() {
    for (len, fault, wanted) in [
        (127, 0, Error::BadLength),
        (129, 0, Error::BadLength),
        (128, 1 << 7, Error::Controller(1 << 7)),
    ] {
        let mut card = ready(len, fault);
        let mut out = [0xff; 512];
        assert_eq!(card.read_sector(0, &mut out), Err(wanted));
        assert_eq!(out, [0xff; 512]);
        assert_eq!(card.sectors(), 0);
        assert!(!card.into_host().powered);
    }
    let mut card = ready(128, 0);
    card.host.regs.detect_edge = true;
    assert_eq!(card.check_media(), Err(Error::Removed));
    assert!(!card.into_host().powered);

    let mut card = ready(128, 0);
    card.host.regs.remove_at = Some(5);
    let mut out = [0xff; 512];
    assert_eq!(card.read_sector(0, &mut out), Err(Error::Removed));
    assert_eq!(out, [0xff; 512]);
    assert!(!card.into_host().powered);
}

#[test]
fn faults_outrank_completion_and_acceptance_is_separate() {
    let mut ctl = Controller::new(Fake::default());
    ctl.prepare().unwrap();
    ctl.start(Command::Idle).unwrap();
    ctl.regs.accepted = START;
    assert_eq!(ctl.poll_response(), Ok(Poll::Pending));
    ctl.regs.raw |= 1 << 12;
    assert_eq!(ctl.poll_response(), Err(Error::Controller(1 << 12)));
}

#[test]
fn native_stop_retires_a_pending_cmd17_before_gating_the_clock() {
    use crate::sd::StreamingCard;

    let mut card = ready(128, 0);
    card.host.require_checked_retirement();
    let mut card = StreamingCard::new(card);
    card.enable_streaming();
    let mut sector = [0xaa; 512];
    assert_eq!(
        card.read_sector(5, &mut sector),
        Err(crate::sd::StreamingError::Pending)
    );
    let mut ctl = card.shutdown();
    assert_eq!(ctl.power_off_checked(), Ok(()));
    assert_eq!(sector, [0xaa; 512]);
    let writes = &ctl.regs.writes;
    let command = writes
        .iter()
        .rposition(|&(address, _)| address == CMD)
        .unwrap();
    assert_eq!(writes[command], (CMD, 0xa000_2351));
    assert_eq!(
        writes[command + 1..],
        [(RESET, 0x0002_0002), (CARD_GATE, 0x0100_0100)]
    );
}

#[cfg(feature = "audio-engine-output-irq")]
#[test]
fn canceled_browse_read_drains_before_the_source_reads_a_different_sector() {
    use crate::sd::{StreamingCard, StreamingError};

    let mut card = StreamingCard::new(ready(128, 0));
    card.enable_streaming();
    let mut sector = [0xaa; 512];
    assert_eq!(
        card.read_sector(5, &mut sector),
        Err(StreamingError::Pending)
    );
    assert_eq!(card.pending_lba(), Some(5));
    loop {
        match card.retire_read() {
            Err(StreamingError::Pending) => assert_eq!(card.pending_lba(), Some(5)),
            result => {
                assert_eq!(result, Ok(()));
                break;
            }
        }
    }
    assert_eq!(card.pending_lba(), None);
    assert_eq!(sector, [0xaa; 512]);
    while card.read_sector(6, &mut sector) == Err(StreamingError::Pending) {}
    assert_eq!(card.pending_lba(), None);
    assert_ne!(sector, [0xaa; 512]);
}

#[test]
fn native_retirement_cannot_accept_a_lost_reset_or_gate_write() {
    for lose_reset in [false, true] {
        let mut ctl = ready(128, 0).into_host();
        ctl.regs.lose_reset = lose_reset;
        ctl.regs.lose_gate = !lose_reset;
        ctl.require_checked_retirement();
        ctl.start(Command::Read(5)).unwrap();
        ctl.abort();
        let writes = ctl.regs.writes.len();
        assert_eq!(ctl.power_off_checked(), Err(Error::Invalidated));
        assert_eq!(ctl.regs.writes.len(), writes);
        assert_eq!(ctl.regs.card_gate, 0);
    }
}

#[test]
fn remount_rejects_a_remove_and_reinsert_edge() {
    let mut ctl = Controller::new(Fake {
        detect_edge: true,
        ..Fake::default()
    });
    assert_eq!(ctl.prepare_same_card(), Err(Error::Removed));
    assert!(ctl.regs.writes.is_empty());
}

#[test]
fn remount_rechecks_transient_busy_before_cmd0_each_time() {
    let mut host = ready(128, 0).into_host();
    host.require_checked_retirement();
    for _ in 0..2 {
        // Leave a CMD17 pending, as on native starvation.
        host.start(Command::Read(5)).unwrap();
        host.power_off_checked().unwrap();
        let from = host.regs.writes.len();
        host.prepare_same_card().unwrap();
        host.regs.bootstrap_samples.set(0);
        host.regs.bootstrap_busy_through = 4;
        let mut card = OwnedCard::init_owned(host, NATIVE_LIMITS)
            .map_err(|(error, _)| error)
            .unwrap();
        card.host.regs.bootstrap_busy_through = 0;
        let mut out = [0xff; 512];
        card.read_sector(0, &mut out).unwrap();
        assert_eq!(&out[..8], &[0, 0, 0, 0, 1, 0, 0, 0]);
        host = card.into_host();
        let writes = &host.regs.writes[from..];
        assert_eq!(
            writes
                .iter()
                .filter(|&&write| write == (CMD, Command::Idle.word()))
                .count(),
            1
        );
        assert!(writes.iter().all(|&(reg, _)| reg != GPIO_EOI));
    }
}

#[test]
fn remount_recheck_is_bounded_and_honors_removal() {
    for (tick_us, removed, expected) in [
        (100, false, Error::Timeout(Phase::Idle)),
        (0, false, Error::Timeout(Phase::Idle)),
        (100, true, Error::Removed),
    ] {
        let mut host = ready(128, 0).into_host();
        host.require_checked_retirement();
        host.power_off_checked().unwrap();
        host.prepare_same_card().unwrap();
        host.regs.bootstrap_busy_through = u32::MAX;
        host.regs.remove_during_bootstrap = removed;
        host.regs.tick_us = Some(tick_us);
        let from = host.regs.writes.len();
        let (error, host) = OwnedCard::init_owned(host, NATIVE_LIMITS).err().unwrap();
        assert_eq!(error, expected);
        assert!(
            host.regs.writes[from..]
                .iter()
                .all(|&(reg, _)| reg != CMD && reg != GPIO_EOI)
        );
    }
}

#[test]
fn failed_checked_prepare_preserves_retirement_evidence() {
    let mut absent = Controller::new(Fake {
        absent: true,
        ..Fake::default()
    });
    absent.require_checked_retirement();
    assert_eq!(absent.prepare(), Err(Error::Removed));
    assert!(!absent.retirement_failed());

    for lose_gate in [false, true] {
        let mut host = Controller::new(Fake {
            stuck: true,
            lose_gate,
            ..Fake::default()
        });
        host.require_checked_retirement();
        assert!(host.prepare().is_err());
        assert_eq!(host.retirement_failed(), lose_gate);
        if !lose_gate {
            assert_eq!(host.power_off_checked(), Ok(()));
        }
    }
}

fn commands(card: &OwnedCard<Controller<Fake>>) -> Vec<u32> {
    card.host
        .regs
        .writes
        .iter()
        .filter_map(|&(reg, value)| (reg == CMD && value != UPDATE_CLOCK).then_some(value & 63))
        .collect()
}

#[test]
fn reads_and_writes_pairs_with_one_data_command_and_explicit_stop() {
    let mut card = ready(256, 0);
    let mut pair = [[0; 512]; 2];
    card.read_sectors(123, &mut pair).unwrap();
    assert!(commands(&card).ends_with(&[18, 12, 13]));
    for (index, bytes) in pair.as_flattened().chunks_exact(4).enumerate() {
        assert_eq!(bytes, (index as u32).to_le_bytes());
    }

    card.host.regs.full_at = Some(7);
    card.write_sectors(456, &pair).unwrap();
    assert_eq!(card.host.regs.full_at, None);
    assert!(commands(&card).ends_with(&[25, 12, 13]));
    assert_eq!(card.host.regs.written, (0..256).collect::<Vec<_>>());
    for (lba, command) in [(123, 0xa000_2352), (456, 0xa000_2759)] {
        assert!(card.host.regs.writes.windows(4).any(
            |writes| writes == [(BLKSIZ, 512), (BYTCNT, 1024), (CMDARG, lba), (CMD, command),]
        ));
    }

    card.write_sectors(7, &pair[..1]).unwrap();
    assert!(commands(&card).ends_with(&[24, 13]));
}

#[test]
fn pairs_check_input_before_issuing_commands() {
    let mut card = ready(256, 0);
    let mut data = [[0; 512]; 33];
    assert_eq!(card.read_batch(0, &mut data), Err(Error::BadLength));
    assert_eq!(
        card.read_batch(card.sectors() - 7, &mut data[..8]),
        Err(Error::OutOfRange)
    );
    assert_eq!(
        card.write_sectors(u64::MAX - 5, &data[..8]),
        Err(Error::OutOfRange)
    );
    let initial = commands(&card);
    assert_eq!(card.read_sectors(0, &mut data[..0]), Err(Error::BadLength));
    assert_eq!(card.write_sectors(0, &data), Err(Error::BadLength));
    assert_eq!(
        card.read_sectors(u64::MAX, &mut data[..2]),
        Err(Error::OutOfRange)
    );
    assert_eq!(
        card.write_sectors(card.sectors() - 1, &data[..2]),
        Err(Error::OutOfRange)
    );
    card.write_protected = true;
    assert_eq!(
        card.write_sectors(0, &data[..2]),
        Err(Error::WriteProtected)
    );
    assert_eq!(commands(&card), initial);
}

#[test]
fn pair_read_failures_leave_both_sectors_unpublished() {
    for (length, fault, remove_at, expected) in [
        (255, 0, None, Error::BadLength),
        (256, 1 << 7, None, Error::Controller(1 << 7)),
        (256, 0, Some(129), Error::Removed),
    ] {
        let mut card = ready(length, fault);
        card.host.regs.remove_at = remove_at;
        let mut pair = [[0xa5; 512]; 2];
        assert_eq!(card.read_sectors(0, &mut pair), Err(expected));
        assert_eq!(pair, [[0xa5; 512]; 2]);
        assert_eq!(card.read_sectors(0, &mut pair), Err(Error::Invalidated));
        assert!(commands(&card).ends_with(&[18]));
        assert!(!card.host.powered);
    }
}

#[test]
fn pairs_require_successful_stop_and_post_stop_readiness() {
    let mut pair = [[0xa5; 512]; 2];
    let mut card = ready(256, 0);
    card.host.regs.stop_status = 1 << 22;
    assert_eq!(
        card.read_sectors(0, &mut pair),
        Err(Error::CardStatus(1 << 22))
    );
    assert_eq!(pair, [[0xa5; 512]; 2]);
    assert!(commands(&card).ends_with(&[18, 12]));

    let mut card = ready(256, 0);
    card.host.regs.remove_on_stop = true;
    assert_eq!(card.write_sectors(0, &pair), Err(Error::Removed));
    assert!(commands(&card).ends_with(&[25, 12]));

    let mut card = ready(256, 0);
    card.host.regs.stop_busy_stall = true;
    assert_eq!(
        card.write_sectors(0, &pair),
        Err(Error::Timeout(Phase::Idle))
    );
    assert!(commands(&card).ends_with(&[25, 12]));
    assert!(!card.host.powered);

    let mut card = ready(256, 0);
    card.host.regs.bad_write_status = true;
    assert_eq!(card.write_sectors(0, &pair), Err(Error::CardStatus(0x700)));
    assert!(commands(&card).ends_with(&[25, 12, 13]));
}

#[test]
fn pair_write_rejects_short_completion_and_reports_data_faults() {
    let pair = [[0; 512]; 2];
    let mut card = ready(256, 0);
    card.host.regs.early_write_done = true;
    assert_eq!(card.write_sectors(0, &pair), Err(Error::BadLength));
    assert!(commands(&card).ends_with(&[25]));

    let mut card = ready(256, 0);
    card.host.regs.write_fault = 1 << 7;
    assert_eq!(card.write_sectors(0, &pair), Err(Error::Controller(1 << 7)));
    assert!(commands(&card).ends_with(&[25]));
}

#[test]
fn file_batches_use_exact_sector_counts_and_retire_on_late_removal() {
    for count in 1..=32 {
        let words = count as u32 * 128;
        let mut card = ready(words, 0);
        // The non-player host samples time once per word. At 100 us
        // per sample, 4096 words alone exceed the 100 ms data budget.
        card.host.regs.tick_us = Some(10);
        let mut sectors = [[0; 512]; 32];
        let data = &mut sectors[..count];
        let start = card.sectors() - count as u64;
        card.read_batch(start, data).unwrap();
        assert!(commands(&card).ends_with(if count == 1 { &[17] } else { &[18, 12, 13] }));
        card.write_sectors(start, data).unwrap();
        assert!(commands(&card).ends_with(if count == 1 { &[24, 13] } else { &[25, 12, 13] }));
        assert_eq!(card.host.regs.written, (0..words).collect::<Vec<_>>());
    }
    let mut card = ready(4096, 0);
    card.host.regs.tick_us = Some(10);
    card.host.regs.remove_at = Some(4070);
    assert_eq!(card.read_batch(0, &mut [[0; 512]; 32]), Err(Error::Removed));
    assert!(!card.host.powered);
}

#[test]
fn full_bank_keeps_the_data_deadline() {
    let mut card = ready(4096, 0);
    card.host.regs.tick_us = Some(2_000);
    assert_eq!(
        card.read_batch(0, &mut [[0; 512]; 32]),
        Err(Error::Timeout(Phase::Data))
    );
    assert!(!card.host.powered);
}

mod width;

mod poll_batch;
