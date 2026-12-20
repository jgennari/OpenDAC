extern crate std;

use super::*;

const QUIET: Boundary = Boundary {
    audio_stopped: true,
    storage_idle: true,
    worker_parked: true,
    other_clients_ready: true,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Operation {
    Write(u32, u32),
    Settle,
}

struct Model {
    words: [u32; 7],
    operations: std::vec::Vec<Operation>,
    ignored_write: Option<u32>,
    lock_failures: usize,
    waited: bool,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            words: [0x4020, 0x9501, 1, 0, 1, 0x0330, 0x0100],
            operations: std::vec::Vec::new(),
            ignored_write: None,
            lock_failures: 0,
            waited: false,
        }
    }
}

impl Registers for Model {
    fn read(&mut self, offset: u32) -> u32 {
        self.words[offset as usize / 4]
    }

    fn write(&mut self, offset: u32, value: u32) {
        self.operations.push(Operation::Write(offset, value));
        if self.ignored_write == Some(offset) {
            self.ignored_write = None;
            return;
        }
        let old = self.read(offset);
        let mask = value >> 16;
        match offset {
            CLKSEL0 | APLL1 => assert_eq!(self.read(MODE) & 1, 0),
            MODE if value & 1 != 0 => {
                assert!(self.waited);
                assert_ne!(self.read(APLL1) & u32::from(LOCK), 0);
            }
            MODE => self.waited = false,
            _ => panic!("unexpected register write"),
        }
        self.words[offset as usize / 4] = (old & !mask) | (value & mask);
        if offset == APLL1 {
            self.words[offset as usize / 4] &= !u32::from(LOCK);
        }
    }

    fn wait_for_lock_settling(&mut self) {
        assert_eq!(self.read(MODE) & 1, 0);
        self.operations.push(Operation::Settle);
        self.waited = true;
        if self.lock_failures == 0 {
            self.words[APLL1 as usize / 4] |= u32::from(LOCK);
        } else {
            self.lock_failures -= 1;
        }
    }
}

fn expected(rate: Rate) -> [Operation; 5] {
    use Operation::{Settle, Write};
    let (core, postdiv2) = match rate {
        Rate::Idle => (0, 0x100),
        Rate::Playback => (3, 0x40),
    };
    [
        Write(MODE, 0x0001_0000),
        Write(CLKSEL0, 0x7007_0000 | core),
        Write(APLL1, 0x01c0_0000 | postdiv2),
        Settle,
        Write(MODE, 0x0001_0001),
    ]
}

#[test]
fn enter_and_restore_idle_in_order() {
    let mut clocks = Controller::from_idle(Model::default()).unwrap();
    let mut timing = std::vec::Vec::new();
    for target in [Rate::Playback, Rate::Idle] {
        clocks
            .set_rate(target, QUIET, |observed| {
                timing.push(observed);
                true
            })
            .unwrap();
        assert_eq!(clocks.confirmed(), Some(target));
        assert_eq!(
            target.apll_hz() / (u32::from(target.i2s1_divider_field()) + 1),
            48_000_000
        );
    }
    assert_eq!(timing, [Some(Rate::Playback), Some(Rate::Idle)]);
    assert_eq!(
        clocks.registers.operations,
        [expected(Rate::Playback), expected(Rate::Idle)].concat()
    );
    assert_eq!(clocks.registers.words, Model::default().words);
}

#[test]
fn every_quiet_condition_is_required_in_both_directions() {
    let mut clocks = Controller::from_idle(Model::default()).unwrap();
    for target in [Rate::Playback, Rate::Idle] {
        let before = clocks.registers.operations.len();
        for boundary in [
            Boundary {
                audio_stopped: false,
                ..QUIET
            },
            Boundary {
                storage_idle: false,
                ..QUIET
            },
            Boundary {
                worker_parked: false,
                ..QUIET
            },
            Boundary {
                other_clients_ready: false,
                ..QUIET
            },
        ] {
            assert_eq!(
                clocks.set_rate(target, boundary, |_| panic!("busy")),
                Err(Error::Busy)
            );
        }
        assert_eq!(clocks.registers.operations.len(), before);
        clocks.set_rate(target, QUIET, |_| true).unwrap();
        assert_eq!(
            clocks.set_rate(target, Boundary::default(), |_| panic!("no change")),
            Ok(())
        );
    }
}

#[test]
fn wrong_handoff_and_later_drift_refuse_writes() {
    let mut model = Model::default();
    model.words[CLKSEL0 as usize / 4] ^= 1 << 15;
    assert!(matches!(
        Controller::from_idle(model),
        Err(Error::HandoffMismatch)
    ));
    let mut clocks = Controller::from_idle(Model::default()).unwrap();
    clocks.registers.words[APLL1 as usize / 4] ^= u32::from(LOCK);
    assert_eq!(
        clocks.set_rate(Rate::Playback, QUIET, |_| panic!("unknown")),
        Err(Error::Unknown)
    );
    assert_eq!(clocks.confirmed(), None);
    assert!(clocks.registers.operations.is_empty());
}

#[test]
fn checks_masked_write_readbacks_before_advancing() {
    for (offset, fault) in [
        (MODE, Fault::SlowMode),
        (CLKSEL0, Fault::CoreDividers),
        (APLL1, Fault::PllDivider),
    ] {
        let mut clocks = Controller::from_idle(Model::default()).unwrap();
        clocks.registers.ignored_write = Some(offset);
        assert_eq!(
            clocks.set_rate(Rate::Playback, QUIET, |observed| observed
                == Some(Rate::Idle)),
            Err(Error::Clock {
                fault,
                recovery_fault: None,
            })
        );
        assert_eq!(clocks.confirmed(), Some(Rate::Idle));
        assert_eq!(clocks.registers.words, Model::default().words);
    }
}

#[test]
fn never_selects_unlocked_pll_and_verifies_recovery() {
    for lock_failures in [1, 2] {
        let mut clocks = Controller::from_idle(Model::default()).unwrap();
        clocks.registers.lock_failures = lock_failures;
        let recovery_fault = (lock_failures == 2).then_some(Fault::LockTimeout);
        let recovered = recovery_fault.is_none().then_some(Rate::Idle);
        assert_eq!(
            clocks.set_rate(Rate::Playback, QUIET, |observed| {
                assert_eq!(observed, recovered);
                true
            }),
            Err(Error::Clock {
                fault: Fault::LockTimeout,
                recovery_fault,
            })
        );
        assert_eq!(
            &clocks.registers.operations[..4],
            &expected(Rate::Playback)[..4]
        );
        assert_eq!(clocks.confirmed(), recovered);
        if recovered.is_none() {
            assert_eq!(clocks.registers.read(MODE) & 1, 0);
            let before = clocks.registers.operations.len();
            assert_eq!(
                clocks.set_rate(Rate::Idle, QUIET, |_| panic!("unknown")),
                Err(Error::Unknown)
            );
            assert_eq!(clocks.registers.operations.len(), before);
        }
    }
}

#[test]
fn invalid_timing_rolls_back_before_publishing() {
    let mut clocks = Controller::from_idle(Model::default()).unwrap();
    let mut verified = std::vec::Vec::new();
    assert_eq!(
        clocks.set_rate(Rate::Playback, QUIET, |observed| {
            verified.push(observed);
            observed == Some(Rate::Idle)
        }),
        Err(Error::Timing {
            recovery_fault: None,
        })
    );
    assert_eq!(verified, [Some(Rate::Playback), Some(Rate::Idle)]);
    assert_eq!(clocks.confirmed(), Some(Rate::Idle));

    assert_eq!(
        clocks.set_rate(Rate::Playback, QUIET, |_| false),
        Err(Error::Timing {
            recovery_fault: None,
        })
    );
    assert_eq!(clocks.confirmed(), None);
    assert_eq!(clocks.registers.words, Model::default().words);
}

#[test]
fn failed_idle_restore_can_be_retried_after_verified_recovery() {
    let mut model = Model::default();
    model.words[MODE as usize / 4] |= 0x30;
    let mut clocks = Controller::from_idle(model).unwrap();
    clocks.set_rate(Rate::Playback, QUIET, |_| true).unwrap();
    clocks.registers.lock_failures = 1;
    assert_eq!(
        clocks.set_rate(Rate::Idle, QUIET, |observed| {
            assert_eq!(observed, Some(Rate::Playback));
            true
        }),
        Err(Error::Clock {
            fault: Fault::LockTimeout,
            recovery_fault: None,
        })
    );
    assert_eq!(clocks.confirmed(), Some(Rate::Playback));
    clocks.set_rate(Rate::Idle, QUIET, |_| true).unwrap();
    assert_eq!(clocks.confirmed(), Some(Rate::Idle));
    assert_eq!(clocks.registers.read(MODE), 0x31);
}
