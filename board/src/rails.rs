//! Offline CS43131 external VCP_FILT sequencing. See docs/rails-policy.md.

const POWER: u32 = 0x020000;
const CLASS_H: u32 = 0x0b0000;
const PCM_CONTROL: u32 = 0x090003;
const STATUS_1: u32 = 0x0f0000;
const MASK_1: u32 = 0x0f0010;
const PDN_HP: u8 = 0x10;
const PDN_ASP: u8 = 0x40;
const PDN_DSD: u8 = 0x20;
const PDN_XSP: u8 = 0x80;
const PDN_DONE: u8 = 0x01;
const CLOCK_ERRORS: u8 = 0x0a;
const EXT_VCPFILT: u8 = 0x01;
const HV_EN: u8 = 0x02;
const EXTERNAL_HV: u8 = EXT_VCPFILT | HV_EN;
const RAIL_GUARD_US: u32 = 8_000;
const POLL_INTERVAL_US: u32 = 1_000;
const POLL_ATTEMPTS: usize = 101;

/// Board-specific findings from electrical evidence. Leave unknown fields false.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Evidence {
    /// GPIO2.2's role and polarity, and how VP and VA/VCP/VL/VD are sequenced.
    pub codec_supplies: bool,
    /// The actual RESET net, polarity and independence from the rail controls.
    pub reset: bool,
    /// GPIO1.4's role and polarity, the two VCP_FILT nets, and control of both.
    pub external_supplies: bool,
    /// Trustworthy voltage and source-impedance observations on both rails.
    pub rail_measurements: bool,
    /// Independent output isolation that stays engaged through codec/bus faults.
    pub independent_mute: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    MutedRails,
    LivePcm,
    Fault,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Engage and verify independent isolation. It stays engaged for the attempt.
    IsolateOutput,
    /// Confirm VP and VA/VCP/VL/VD are all off before startup.
    VerifyCoreSuppliesOff,
    /// Complete only after the physical RESET level is confirmed.
    AssertReset,
    ReleaseReset,
    /// Enabling VP confirms 3.3–5.25 V. Disabling confirms VP is off.
    SetVp(bool),
    /// Enabling confirms VA/VCP/VL/VD in spec. Disabling confirms all four off.
    SetCoreSupplies(bool),
    WaitUs(u32),
    /// Reads and writes use crate::codec::ADDRESS. Writes require I²C ACK.
    Read(u32),
    Write(u32, u8),
    SetExternalSupplies(bool),
    MeasureExternalMillivolts,
    MeasureExternalImpedanceOhms,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Complete,
    Register(u8),
    Millivolts { positive: i32, negative: i32 },
    ImpedanceOhms { positive: u32, negative: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error<E> {
    MissingEvidence,
    InvalidState(State),
    Execution {
        action: Action,
        source: E,
    },
    UnexpectedReply {
        action: Action,
        reply: Reply,
    },
    RegisterMismatch {
        register: u32,
        mask: u8,
        expected: u8,
        actual: u8,
    },
    ExternalVoltage {
        positive: i32,
        negative: i32,
    },
    ClockFault(u8),
    StalePdnDone,
    Timeout(Action),
}

/// One offline executor owns the observed device for the life of this policy.
/// Each action must complete and every read must be fresh. Return an error for
/// a NACK, unverified condition or unavailable observation. Wait completion
/// means the requested minimum elapsed. Executors must bound their own calls.
pub struct Policy<F> {
    evidence: Evidence,
    state: State,
    execute: F,
}

impl<F, E> Policy<F>
where
    F: FnMut(Action) -> Result<Reply, E>,
{
    pub const fn new(evidence: Evidence, execute: F) -> Self {
        Self {
            evidence,
            state: State::Off,
            execute,
        }
    }

    /// Model shutdown of an independently established live PCM session.
    /// The executor owns its power and status registers and keeps PCM clocks
    /// available through PDN_DONE. Startup never enters this state.
    pub const fn for_live_pcm(evidence: Evidence, execute: F) -> Self {
        Self {
            evidence,
            state: State::LivePcm,
            execute,
        }
    }

    pub const fn state(&self) -> State {
        self.state
    }

    pub fn startup(&mut self) -> Result<(), Error<E>> {
        if self.state != State::Off {
            return Err(Error::InvalidState(self.state));
        }
        self.begin()?;
        self.startup_sequence()?;
        self.state = State::MutedRails;
        Ok(())
    }

    pub fn shutdown(&mut self) -> Result<(), Error<E>> {
        let live = match self.state {
            State::LivePcm => true,
            State::MutedRails => false,
            state => return Err(Error::InvalidState(state)),
        };
        self.begin()?;
        self.shutdown_sequence(live)?;
        self.state = State::Off;
        Ok(())
    }

    fn begin(&mut self) -> Result<(), Error<E>> {
        // An error may leave the last action partially applied. Never issue
        // speculative cleanup or reuse this policy after a failed attempt.
        self.state = State::Fault;
        let Evidence {
            codec_supplies,
            reset,
            external_supplies,
            rail_measurements,
            independent_mute,
        } = self.evidence;
        if !(codec_supplies && reset && external_supplies && rail_measurements && independent_mute)
        {
            return Err(Error::MissingEvidence);
        }
        self.complete(Action::IsolateOutput)
    }

    fn startup_sequence(&mut self) -> Result<(), Error<E>> {
        self.complete(Action::VerifyCoreSuppliesOff)?;
        self.complete(Action::AssertReset)?;
        self.poll(Action::MeasureExternalImpedanceOhms, Self::high_impedance)?;
        self.complete(Action::SetVp(true))?;
        self.complete(Action::SetCoreSupplies(true))?;
        self.complete(Action::WaitUs(1_000))?;
        self.complete(Action::ReleaseReset)?;
        self.complete(Action::WaitUs(1_500))?;

        self.identify()?;
        self.check(POWER, 0xff, 0xfe)?;
        self.set_bits(PCM_CONTROL, 0x03)?;
        let mode = self.read(CLASS_H)?;
        Self::check_value(CLASS_H, EXT_VCPFILT, 0, mode)?;
        self.write_verified(CLASS_H, mode | EXTERNAL_HV)?;
        self.complete(Action::WaitUs(RAIL_GUARD_US))?;
        self.poll(Action::MeasureExternalImpedanceOhms, Self::high_impedance)?;
        self.complete(Action::SetExternalSupplies(true))?;
        self.poll(Action::MeasureExternalMillivolts, Self::operating_voltage)?;
        self.check(POWER, 0xff, 0xfe)
    }

    fn shutdown_sequence(&mut self, live: bool) -> Result<(), Error<E>> {
        self.identify()?;
        let mode = self.read(CLASS_H)?;
        Self::check_value(CLASS_H, EXTERNAL_HV, EXTERNAL_HV, mode)?;
        let power = self.read(POWER)?;
        let pcm_power = PDN_HP | PDN_ASP | PDN_DSD | PDN_XSP;
        let expected = if live { PDN_DSD | PDN_XSP } else { pcm_power };
        Self::check_value(POWER, pcm_power, expected, power)?;

        if live {
            // Section 5.8.1 specifies these writes without a readback contract.
            self.complete(Action::Write(0x010010, 0x99))?;
            self.complete(Action::Write(0x080046, 0x21))?;
        }
        self.set_bits(PCM_CONTROL, 0x03)?;
        self.complete(Action::WaitUs(150_000))?;

        if live {
            let mask = self.read(MASK_1)?;
            self.write_verified(MASK_1, mask & !PDN_DONE)?;
            // Status 1 is read-to-clear. Reject a flag that is still asserted.
            self.read_status()?;
            if self.read_status()? & PDN_DONE != 0 {
                return Err(Error::StalePdnDone);
            }
            // The mute guard spans a long wait. Reject stale assumptions before
            // either power transition, even with independent isolation.
            self.check(PCM_CONTROL, 3, 3)?;
            self.check(POWER, 0xff, power)?;
            self.power_down_headphones(power)?;
            self.poll(Action::Read(STATUS_1), |action, reply| {
                Ok(Self::checked_status(action, reply)? & PDN_DONE != 0)
            })?;
            self.check(POWER, 0xff, power | PDN_HP)?;
            self.write_verified(POWER, power | PDN_HP | PDN_ASP)?;
            self.write_verified(MASK_1, mask)?;
        } else {
            // PDN_HP has been asserted since reset. There is no new edge to poll.
            self.power_down_headphones(power)?;
        }

        self.complete(Action::SetExternalSupplies(false))?;
        self.poll(Action::MeasureExternalImpedanceOhms, Self::high_impedance)?;
        self.write_verified(CLASS_H, mode & !EXTERNAL_HV)?;
        if live {
            self.complete(Action::Write(0x080046, 0x20))?;
            self.complete(Action::Write(0x010010, 0x00))?;
        }
        self.complete(Action::AssertReset)?;
        self.complete(Action::SetCoreSupplies(false))?;
        self.complete(Action::SetVp(false))
    }

    fn power_down_headphones(&mut self, power: u8) -> Result<(), Error<E>> {
        self.write_verified(POWER, power | PDN_HP)?;
        self.complete(Action::WaitUs(RAIL_GUARD_US))
    }

    fn identify(&mut self) -> Result<(), Error<E>> {
        self.check(0x010000, 0xff, 0x43)?;
        self.check(0x010001, 0xff, 0x13)?;
        self.check(0x010002, 0xf0, 0x10)
    }

    fn high_impedance(action: Action, reply: Reply) -> Result<bool, Error<E>> {
        match reply {
            Reply::ImpedanceOhms { positive, negative } => {
                Ok(positive > 1_000 && negative > 10_000)
            }
            _ => Err(Error::UnexpectedReply { action, reply }),
        }
    }

    fn operating_voltage(action: Action, reply: Reply) -> Result<bool, Error<E>> {
        match reply {
            Reply::Millivolts { positive, negative } => {
                if !(0..=3_150).contains(&positive) || !(-3_150..=0).contains(&negative) {
                    return Err(Error::ExternalVoltage { positive, negative });
                }
                // The operating window also satisfies the strict ±2.6 V thresholds.
                Ok(positive >= 2_850 && negative <= -2_850)
            }
            _ => Err(Error::UnexpectedReply { action, reply }),
        }
    }

    fn poll(
        &mut self,
        action: Action,
        check: impl Fn(Action, Reply) -> Result<bool, Error<E>>,
    ) -> Result<(), Error<E>> {
        for attempt in 0..POLL_ATTEMPTS {
            if attempt != 0 {
                self.complete(Action::WaitUs(POLL_INTERVAL_US))?;
            }
            if check(action, self.perform(action)?)? {
                return Ok(());
            }
        }
        Err(Error::Timeout(action))
    }

    fn read_status(&mut self) -> Result<u8, Error<E>> {
        let action = Action::Read(STATUS_1);
        Self::checked_status(action, self.perform(action)?)
    }

    fn checked_status(action: Action, reply: Reply) -> Result<u8, Error<E>> {
        let status = Self::register_reply(action, reply)?;
        if status & CLOCK_ERRORS != 0 {
            return Err(Error::ClockFault(status));
        }
        Ok(status)
    }

    fn set_bits(&mut self, register: u32, bits: u8) -> Result<(), Error<E>> {
        let value = self.read(register)?;
        self.write_verified(register, value | bits)
    }

    fn write_verified(&mut self, register: u32, value: u8) -> Result<(), Error<E>> {
        self.complete(Action::Write(register, value))?;
        self.check(register, 0xff, value)
    }

    fn check(&mut self, register: u32, mask: u8, expected: u8) -> Result<(), Error<E>> {
        Self::check_value(register, mask, expected, self.read(register)?)
    }

    fn check_value(register: u32, mask: u8, expected: u8, actual: u8) -> Result<(), Error<E>> {
        if actual & mask != expected {
            return Err(Error::RegisterMismatch {
                register,
                mask,
                expected,
                actual,
            });
        }
        Ok(())
    }

    fn read(&mut self, register: u32) -> Result<u8, Error<E>> {
        let action = Action::Read(register);
        Self::register_reply(action, self.perform(action)?)
    }

    fn register_reply(action: Action, reply: Reply) -> Result<u8, Error<E>> {
        match reply {
            Reply::Register(value) => Ok(value),
            _ => Err(Error::UnexpectedReply { action, reply }),
        }
    }

    fn complete(&mut self, action: Action) -> Result<(), Error<E>> {
        match self.perform(action)? {
            Reply::Complete => Ok(()),
            reply => Err(Error::UnexpectedReply { action, reply }),
        }
    }

    fn perform(&mut self, action: Action) -> Result<Reply, Error<E>> {
        (self.execute)(action).map_err(|source| Error::Execution { action, source })
    }
}

#[cfg(test)]
mod tests {
    use super::{Action::*, Reply::*, *};

    const EVIDENCE: Evidence = Evidence {
        codec_supplies: true,
        reset: true,
        external_supplies: true,
        rail_measurements: true,
        independent_mute: true,
    };

    const HI_Z: Reply = ImpedanceOhms {
        positive: 1_001,
        negative: 10_001,
    };
    const VOLTAGE: Reply = Millivolts {
        positive: 2_850,
        negative: -3_150,
    };

    const START: &[(Action, Reply)] = &[
        (IsolateOutput, Complete),
        (VerifyCoreSuppliesOff, Complete),
        (AssertReset, Complete),
        (MeasureExternalImpedanceOhms, HI_Z),
        (SetVp(true), Complete),
        (SetCoreSupplies(true), Complete),
        (WaitUs(1_000), Complete),
        (ReleaseReset, Complete),
        (WaitUs(1_500), Complete),
        (Read(0x010000), Register(0x43)),
        (Read(0x010001), Register(0x13)),
        (Read(0x010002), Register(0x12)),
        (Read(0x020000), Register(0xfe)),
        (Read(0x090003), Register(0xac)),
        (Write(0x090003, 0xaf), Complete),
        (Read(0x090003), Register(0xaf)),
        (Read(0x0b0000), Register(0x1e)),
        (Write(0x0b0000, 0x1f), Complete),
        (Read(0x0b0000), Register(0x1f)),
        (WaitUs(8_000), Complete),
        (MeasureExternalImpedanceOhms, HI_Z),
        (SetExternalSupplies(true), Complete),
        (
            MeasureExternalMillivolts,
            Millivolts {
                positive: 2_600,
                negative: -3_000,
            },
        ),
        (WaitUs(1_000), Complete),
        (MeasureExternalMillivolts, VOLTAGE),
        (Read(0x020000), Register(0xfe)),
    ];

    const STOP_MUTED: &[(Action, Reply)] = &[
        (IsolateOutput, Complete),
        (Read(0x010000), Register(0x43)),
        (Read(0x010001), Register(0x13)),
        (Read(0x010002), Register(0x10)),
        (Read(0x0b0000), Register(0x1f)),
        (Read(0x020000), Register(0xfe)),
        (Read(0x090003), Register(0xaf)),
        (Write(0x090003, 0xaf), Complete),
        (Read(0x090003), Register(0xaf)),
        (WaitUs(150_000), Complete),
        (Write(0x020000, 0xfe), Complete),
        (Read(0x020000), Register(0xfe)),
        (WaitUs(8_000), Complete),
        (SetExternalSupplies(false), Complete),
        (MeasureExternalImpedanceOhms, HI_Z),
        (Write(0x0b0000, 0x1c), Complete),
        (Read(0x0b0000), Register(0x1c)),
        (AssertReset, Complete),
        (SetCoreSupplies(false), Complete),
        (SetVp(false), Complete),
    ];

    const STOP_LIVE: &[(Action, Reply)] = &[
        (IsolateOutput, Complete),
        (Read(0x010000), Register(0x43)),
        (Read(0x010001), Register(0x13)),
        (Read(0x010002), Register(0x10)),
        (Read(0x0b0000), Register(0x1f)),
        (Read(0x020000), Register(0xa6)),
        (Write(0x010010, 0x99), Complete),
        (Write(0x080046, 0x21), Complete),
        (Read(0x090003), Register(0xac)),
        (Write(0x090003, 0xaf), Complete),
        (Read(0x090003), Register(0xaf)),
        (WaitUs(150_000), Complete),
        (Read(0x0f0010), Register(0x87)),
        (Write(0x0f0010, 0x86), Complete),
        (Read(0x0f0010), Register(0x86)),
        (Read(0x0f0000), Register(1)),
        (Read(0x0f0000), Register(0)),
        (Read(0x090003), Register(0xaf)),
        (Read(0x020000), Register(0xa6)),
        (Write(0x020000, 0xb6), Complete),
        (Read(0x020000), Register(0xb6)),
        (WaitUs(8_000), Complete),
        (Read(0x0f0000), Register(0)),
        (WaitUs(1_000), Complete),
        (Read(0x0f0000), Register(1)),
        (Read(0x020000), Register(0xb6)),
        (Write(0x020000, 0xf6), Complete),
        (Read(0x020000), Register(0xf6)),
        (Write(0x0f0010, 0x87), Complete),
        (Read(0x0f0010), Register(0x87)),
        (SetExternalSupplies(false), Complete),
        (
            MeasureExternalImpedanceOhms,
            ImpedanceOhms {
                positive: 1_001,
                negative: 10_000,
            },
        ),
        (WaitUs(1_000), Complete),
        (MeasureExternalImpedanceOhms, HI_Z),
        (Write(0x0b0000, 0x1c), Complete),
        (Read(0x0b0000), Register(0x1c)),
        (Write(0x080046, 0x20), Complete),
        (Write(0x010010, 0x00), Complete),
        (AssertReset, Complete),
        (SetCoreSupplies(false), Complete),
        (SetVp(false), Complete),
    ];

    #[test]
    fn missing_evidence_stops_before_any_action() {
        for evidence in [
            Evidence {
                codec_supplies: false,
                ..EVIDENCE
            },
            Evidence {
                reset: false,
                ..EVIDENCE
            },
            Evidence {
                external_supplies: false,
                ..EVIDENCE
            },
            Evidence {
                rail_measurements: false,
                ..EVIDENCE
            },
            Evidence {
                independent_mute: false,
                ..EVIDENCE
            },
        ] {
            let execute = |_| -> Result<Reply, ()> { panic!("unverified board action") };
            let mut policy = Policy::new(evidence, execute);
            assert_eq!(policy.startup(), Err(Error::MissingEvidence));
            assert_eq!(policy.state(), State::Fault);
            let mut policy = Policy::for_live_pcm(evidence, execute);
            assert_eq!(policy.shutdown(), Err(Error::MissingEvidence));
            assert_eq!(policy.state(), State::Fault);
        }
    }

    #[test]
    fn ordered_startup_and_both_shutdown_paths() {
        let mut script = START.iter().chain(STOP_MUTED);
        let mut policy = Policy::new(EVIDENCE, |action| {
            let &(expected, reply) = script.next().unwrap();
            assert_eq!(action, expected);
            Ok::<_, ()>(reply)
        });
        assert_eq!(policy.shutdown(), Err(Error::InvalidState(State::Off)));
        assert_eq!(policy.startup(), Ok(()));
        assert_eq!(policy.state(), State::MutedRails);
        assert_eq!(
            policy.startup(),
            Err(Error::InvalidState(State::MutedRails))
        );
        assert_eq!(policy.shutdown(), Ok(()));
        assert_eq!(policy.state(), State::Off);
        assert!(script.next().is_none());

        let mut script = STOP_LIVE.iter();
        let mut policy = Policy::for_live_pcm(EVIDENCE, |action| {
            let &(expected, reply) = script.next().unwrap();
            assert_eq!(action, expected);
            Ok::<_, ()>(reply)
        });
        assert_eq!(policy.startup(), Err(Error::InvalidState(State::LivePcm)));
        assert_eq!(policy.shutdown(), Ok(()));
        assert_eq!(policy.state(), State::Off);
        assert!(script.next().is_none());
    }

    #[test]
    fn each_execution_failure_ends_the_attempt_without_rollback() {
        for (entry, script) in [
            (State::Off, START),
            (State::MutedRails, STOP_MUTED),
            (State::LivePcm, STOP_LIVE),
        ] {
            for fail_at in 0..script.len() {
                let mut actions = script.iter().enumerate().take(fail_at + 1);
                let mut policy = Policy {
                    evidence: EVIDENCE,
                    state: entry,
                    execute: |action| {
                        let (index, &(expected, reply)) = actions.next().unwrap();
                        assert_eq!(action, expected);
                        if index == fail_at {
                            Err(index)
                        } else {
                            Ok(reply)
                        }
                    },
                };
                let result = if entry == State::Off {
                    policy.startup()
                } else {
                    policy.shutdown()
                };
                assert_eq!(
                    result,
                    Err(Error::Execution {
                        action: script[fail_at].0,
                        source: fail_at
                    })
                );
                assert_eq!(policy.startup(), Err(Error::InvalidState(State::Fault)));
                assert_eq!(policy.shutdown(), Err(Error::InvalidState(State::Fault)));
                assert!(actions.next().is_none());
            }
        }
    }

    #[test]
    fn bad_observations_stop_before_the_next_action() {
        let invalid = Millivolts {
            positive: 3_000,
            negative: 2_900,
        };
        for (entry, script, index, reply, error) in [
            (
                State::Off,
                START,
                12,
                Register(0xee),
                Error::RegisterMismatch {
                    register: POWER,
                    mask: 0xff,
                    expected: 0xfe,
                    actual: 0xee,
                },
            ),
            (
                State::Off,
                START,
                18,
                Register(0x1e),
                Error::RegisterMismatch {
                    register: CLASS_H,
                    mask: 0xff,
                    expected: 0x1f,
                    actual: 0x1e,
                },
            ),
            (
                State::Off,
                START,
                20,
                Complete,
                Error::UnexpectedReply {
                    action: MeasureExternalImpedanceOhms,
                    reply: Complete,
                },
            ),
            (
                State::Off,
                START,
                22,
                invalid,
                Error::ExternalVoltage {
                    positive: 3_000,
                    negative: 2_900,
                },
            ),
            (
                State::LivePcm,
                STOP_LIVE,
                16,
                Register(1),
                Error::StalePdnDone,
            ),
            (
                State::LivePcm,
                STOP_LIVE,
                17,
                Register(0xac),
                Error::RegisterMismatch {
                    register: PCM_CONTROL,
                    mask: 3,
                    expected: 3,
                    actual: 0xac,
                },
            ),
            (
                State::LivePcm,
                STOP_LIVE,
                25,
                Register(0xa6),
                Error::RegisterMismatch {
                    register: POWER,
                    mask: 0xff,
                    expected: 0xb6,
                    actual: 0xa6,
                },
            ),
            (
                State::LivePcm,
                STOP_LIVE,
                24,
                Register(9),
                Error::ClockFault(9),
            ),
        ] {
            let mut actions = script.iter().take(index + 1).enumerate();
            let mut policy = Policy {
                evidence: EVIDENCE,
                state: entry,
                execute: |action| {
                    let (position, &(expected, valid)) = actions.next().unwrap();
                    assert_eq!(action, expected);
                    Ok::<_, ()>(if position == index { reply } else { valid })
                },
            };
            let result = if entry == State::Off {
                policy.startup()
            } else {
                policy.shutdown()
            };
            assert_eq!(result, Err(error));
            assert_eq!(policy.state(), State::Fault);
            assert!(actions.next().is_none());
        }
    }

    #[test]
    fn exhausted_polls_leave_mode_and_power_untouched_after_timeout() {
        for (entry, script, prefix, action, pending) in [
            (
                State::Off,
                START,
                3,
                MeasureExternalImpedanceOhms,
                ImpedanceOhms {
                    positive: 1_000,
                    negative: 10_001,
                },
            ),
            (
                State::Off,
                START,
                22,
                MeasureExternalMillivolts,
                Millivolts {
                    positive: 3_000,
                    negative: -2_600,
                },
            ),
            (State::LivePcm, STOP_LIVE, 22, Read(STATUS_1), Register(0)),
            (
                State::LivePcm,
                STOP_LIVE,
                31,
                MeasureExternalImpedanceOhms,
                ImpedanceOhms {
                    positive: 1_001,
                    negative: 10_000,
                },
            ),
        ] {
            let mut actions = script[..prefix].iter();
            let mut polls = 0;
            let mut delays = 0;
            let mut policy = Policy {
                evidence: EVIDENCE,
                state: entry,
                execute: |actual| {
                    if let Some(&(expected, reply)) = actions.next() {
                        assert_eq!(actual, expected);
                        return Ok::<_, ()>(reply);
                    }
                    if polls == delays + 1 && polls < 101 {
                        assert_eq!(actual, WaitUs(1_000));
                        delays += 1;
                        return Ok(Complete);
                    }
                    assert_eq!(actual, action);
                    assert!(polls < 101);
                    polls += 1;
                    Ok(pending)
                },
            };
            let result = if entry == State::Off {
                policy.startup()
            } else {
                policy.shutdown()
            };
            assert_eq!(result, Err(Error::Timeout(action)));
            assert_eq!(policy.state(), State::Fault);
            assert_eq!(polls, 101);
            assert_eq!(delays, 100);
        }
    }
}
