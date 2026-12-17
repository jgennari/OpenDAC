use super::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

#[derive(Clone, Copy)]
enum Reply {
    State(u8, u8),
    DiagnosticFailure(u8, [u8; 12]),
    WriteBusy,
    ReadBusy,
}

struct Script {
    test: HardwareTest,
    steps: RefCell<VecDeque<(bool, Reply)>>,
    current: Cell<Option<(u16, bool, Reply)>>,
    next_sequence: Cell<u16>,
    started_at: Cell<Option<Instant>>,
}

impl Script {
    fn run(steps: impl IntoIterator<Item = (bool, Reply)>, once: bool) -> Result<Status, Failure> {
        Self::run_for(HardwareTest::Rail, steps, once)
    }

    fn run_for(
        test: HardwareTest,
        steps: impl IntoIterator<Item = (bool, Reply)>,
        once: bool,
    ) -> Result<Status, Failure> {
        let script = Self {
            test,
            steps: RefCell::new(steps.into_iter().collect()),
            current: Cell::new(None),
            next_sequence: Cell::new(0x12ff),
            started_at: Cell::new(None),
        };
        let result = Session::new(&script, 0x12ff).hardware_test(
            test,
            once,
            Instant::now() + Duration::from_secs(5),
        );
        assert!(script.steps.borrow().is_empty());
        result
    }
}

impl Transport for &Script {
    fn set_report(&self, report: &Report) -> Result<(), &'static str> {
        let (start, response) = self
            .steps
            .borrow_mut()
            .pop_front()
            .expect("unexpected report");
        let sequence = self.next_sequence.get();
        self.next_sequence.set(sequence.wrapping_add(1));
        let [lo, hi] = sequence.to_le_bytes();
        let (opcode, token, delay_ms) = match self.test {
            HardwareTest::Rail => (0x08, b"EchoLab Rail", 25),
            HardwareTest::Amp => (0x09, b"EchoLab Amps", 750),
            HardwareTest::Tone => (10, b"EchoLab 18dB", 3500),
        };
        assert_eq!(report[..5], [1, opcode, lo, hi, u8::from(start)]);
        if start {
            assert_eq!(&report[5..17], token);
            assert_eq!(report[17..], [0; REPORT_LEN - 17]);
        } else {
            assert_eq!(report[5..], [0; REPORT_LEN - 5]);
            if let Some(started_at) = self.started_at.take() {
                assert!(started_at.elapsed() >= Duration::from_millis(delay_ms));
            }
        }
        if matches!(response, Reply::WriteBusy) {
            return Err("write busy");
        }
        self.current.set(Some((sequence, start, response)));
        Ok(())
    }

    fn get_report(&self) -> Result<Report, &'static str> {
        let (sequence, start, response) = self.current.take().expect("unexpected read");
        let opcode = match self.test {
            HardwareTest::Rail => 0x88,
            HardwareTest::Amp => 0x89,
            HardwareTest::Tone => 0x8a,
        };
        match response {
            Reply::State(state, error) => {
                if start && state == QUEUED && error == 0 {
                    self.started_at.set(Some(Instant::now()));
                }
                Ok(reply(opcode, sequence, state, error))
            }
            Reply::DiagnosticFailure(error, detail) => {
                assert!(matches!(opcode, 0x89 | 0x8a));
                let mut report = reply(opcode, sequence, FAILED, error);
                report[6..18].copy_from_slice(&detail);
                Ok(report)
            }
            Reply::WriteBusy | Reply::ReadBusy => Err("read busy"),
        }
    }
}

fn reply(opcode: u8, sequence: u16, state: u8, error: u8) -> Report {
    let [lo, hi] = sequence.to_le_bytes();
    let mut report = [0; REPORT_LEN];
    report[..6].copy_from_slice(&[1, opcode, lo, hi, state, error]);
    report
}

#[test]
fn rejects_wrong_reply_headers_unknown_state_and_nonzero_padding() {
    let sequence = 0x12ff;
    let original = reply(0x88, sequence, COMPLETE, 0);
    for (byte, value) in [(0, 2), (1, 8), (2, 0), (3, 0), (4, 3), (63, 1)] {
        let mut invalid = original;
        invalid[byte] = value;
        assert_eq!(decode(HardwareTest::Rail, &invalid, sequence), None);
    }
}

#[test]
fn hardware_test_replies_require_the_matching_opcode() {
    let sequence = 0x12ff;
    for (test, expected_opcode) in [
        (HardwareTest::Rail, 0x88),
        (HardwareTest::Amp, 0x89),
        (HardwareTest::Tone, 0x8a),
    ] {
        for opcode in [0x88, 0x89, 0x8a] {
            let report = reply(opcode, sequence, COMPLETE, 0);
            assert_eq!(
                decode(test, &report, sequence).is_some(),
                opcode == expected_opcode
            );
        }
    }
}

#[test]
fn amp_sends_one_start_and_delays_its_first_followup_status() {
    let status = Script::run_for(
        HardwareTest::Amp,
        [
            (false, Reply::State(IDLE, 0)),
            (true, Reply::State(QUEUED, 0)),
            (false, Reply::WriteBusy),
            (false, Reply::State(COMPLETE, 0)),
        ],
        true,
    )
    .unwrap();
    assert_eq!(status.json(), r#"{"state":4,"error":0}"#);
}

#[test]
fn tone_sends_one_start_and_polls_after_initial_delay() {
    let status = Script::run_for(
        HardwareTest::Tone,
        [
            (false, Reply::State(IDLE, 0)),
            (true, Reply::State(QUEUED, 0)),
            (false, Reply::State(RUNNING, 0)),
            (false, Reply::State(COMPLETE, 0)),
        ],
        true,
    )
    .unwrap();
    assert_eq!(status.json(), r#"{"state":4,"error":0}"#);
}

#[test]
fn tone_never_retries_failed_status_exchanges() {
    for (response, message) in [
        (Reply::WriteBusy, "write busy"),
        (Reply::ReadBusy, "read busy"),
        (Reply::State(3, 0), "EchoLab Live sent an invalid USB reply"),
    ] {
        let failure = Script::run_for(HardwareTest::Tone, [(false, response)], false).unwrap_err();
        assert_eq!(failure.message, message);
        assert_eq!(failure.status, None);
    }
}

#[test]
fn tone_never_retries_a_failed_poll() {
    let failure = Script::run_for(
        HardwareTest::Tone,
        [
            (false, Reply::State(IDLE, 0)),
            (true, Reply::State(QUEUED, 0)),
            (false, Reply::ReadBusy),
        ],
        true,
    )
    .unwrap_err();
    assert_eq!(failure.message, "read busy");
    assert_eq!(failure.status, None);
}

#[test]
fn status_only_reports_device_state_and_error() {
    for test in [HardwareTest::Rail, HardwareTest::Amp, HardwareTest::Tone] {
        let status = Script::run_for(test, [(false, Reply::State(FAILED, 9))], false).unwrap();
        assert_eq!(status.json(), r#"{"state":5,"error":9}"#);
    }
}

#[test]
fn non_idle_or_idle_with_error_never_starts() {
    for (state, error) in [
        (IDLE, 1),
        (QUEUED, 0),
        (RUNNING, 0),
        (COMPLETE, 0),
        (FAILED, 9),
    ] {
        for test in [HardwareTest::Rail, HardwareTest::Amp, HardwareTest::Tone] {
            let failure =
                Script::run_for(test, [(false, Reply::State(state, error))], true).unwrap_err();
            assert_eq!(
                failure.status,
                Some(Status {
                    state,
                    error,
                    observed: None,
                    recovery: None,
                })
            );
        }
    }
}

#[test]
fn sends_one_start_then_tolerates_a_busy_usb_interval() {
    let mut steps = vec![
        (false, Reply::State(IDLE, 0)),
        (true, Reply::State(QUEUED, 0)),
    ];
    for _ in 0..4 {
        steps.extend([(false, Reply::WriteBusy), (false, Reply::ReadBusy)]);
    }
    steps.extend([
        (false, Reply::State(RUNNING, 0)),
        (false, Reply::State(COMPLETE, 0)),
    ]);
    let status = Script::run(steps, true).unwrap();
    assert_eq!(
        status,
        Status {
            state: COMPLETE,
            error: 0,
            observed: None,
            recovery: None,
        }
    );
}

#[test]
fn start_is_never_retried_and_only_queued_acknowledges_start() {
    for response in [
        Reply::WriteBusy,
        Reply::ReadBusy,
        Reply::State(QUEUED, 1),
        Reply::State(RUNNING, 0),
        Reply::State(COMPLETE, 0),
    ] {
        for test in [HardwareTest::Rail, HardwareTest::Amp, HardwareTest::Tone] {
            assert!(
                Script::run_for(
                    test,
                    [(false, Reply::State(IDLE, 0)), (true, response)],
                    true
                )
                .is_err()
            );
        }
    }
}

#[test]
fn queued_then_complete_can_finish_without_observing_running() {
    let status = Script::run(
        [
            (false, Reply::State(IDLE, 0)),
            (true, Reply::State(QUEUED, 0)),
            (false, Reply::State(COMPLETE, 0)),
        ],
        true,
    )
    .unwrap();
    assert_eq!(status.state, COMPLETE);
}

#[test]
fn device_failure_or_return_to_idle_ends_the_run() {
    for (state, error) in [(FAILED, 9), (IDLE, 0), (COMPLETE, 9)] {
        let failure = Script::run(
            [
                (false, Reply::State(IDLE, 0)),
                (true, Reply::State(QUEUED, 0)),
                (false, Reply::State(state, error)),
            ],
            true,
        )
        .unwrap_err();
        assert_eq!(
            failure.status,
            Some(Status {
                state,
                error,
                observed: None,
                recovery: None,
            })
        );
    }
}

#[test]
fn amp_shutdown_detail_is_scoped_to_diagnostic_failures() {
    let mut reply = [0; 64];
    reply[..7].copy_from_slice(&[1, 0x89, 4, 0, FAILED, 179, 16]);
    let status = decode(HardwareTest::Amp, &reply, 4).unwrap();
    assert_eq!(status.json(), r#"{"state":5,"error":179,"observed":16}"#);
    reply[5] = 41;
    assert!(decode(HardwareTest::Amp, &reply, 4).is_none());
    reply[5] = 46;
    reply[7] = 1;
    assert!(decode(HardwareTest::Amp, &reply, 4).is_none());
}

#[test]
fn once_preserves_primary_failure_with_recovery_timeout() {
    for test in [HardwareTest::Amp, HardwareTest::Tone] {
        let failure = Script::run_for(
            test,
            [
                (false, Reply::State(IDLE, 0)),
                (true, Reply::State(QUEUED, 0)),
                (
                    false,
                    Reply::DiagnosticFailure(179, [16, 1, 2, 101, 16, 64, 80, 0, 0, 26, 32, 0]),
                ),
            ],
            true,
        )
        .unwrap_err();
        assert_eq!(
            failure.status.unwrap().json(),
            concat!(
                r#"{"state":5,"error":179,"observed":16,"recovery":{"version":1,"result_code":2,"result":"timeout","#,
                r#""irq1_count":101,"irq1_first":16,"irq1_last":64,"irq1_or":80,"#,
                r#""b6_readback":0,"f6_readback":0,"finish_receiver_error":26,"irq2":32,"irq2_read_failed":0}}"#,
            )
        );
    }
}

#[test]
fn status_reports_confirmed_recovery_and_irq2_read_failure() {
    for test in [HardwareTest::Amp, HardwareTest::Tone] {
        let status = Script::run_for(
            test,
            [(
                false,
                Reply::DiagnosticFailure(40, [0, 1, 9, 2, 16, 1, 17, 0xb6, 0xf6, 0, 0, 1]),
            )],
            false,
        )
        .unwrap();
        assert_eq!(
            status.json(),
            concat!(
                r#"{"state":5,"error":40,"recovery":{"version":1,"result_code":9,"result":"f6_confirmed","#,
                r#""irq1_count":2,"irq1_first":16,"irq1_last":1,"irq1_or":17,"#,
                r#""b6_readback":182,"f6_readback":246,"finish_receiver_error":0,"irq2":0,"irq2_read_failed":1}}"#,
            )
        );
    }
}

#[test]
fn amp_recovery_result_codes_have_descriptions() {
    let mut report = reply(0x89, 4, FAILED, 179);
    report[7] = 1;
    for (code, description) in [
        (1, "baseline_failed"),
        (2, "timeout"),
        (3, "status_read_failure"),
        (4, "clock_fault"),
        (5, "b6_read_error"),
        (6, "b6_mismatch"),
        (7, "f6_read_error"),
        (8, "f6_mismatch"),
        (9, "f6_confirmed"),
    ] {
        report[8] = code;
        let status = decode(HardwareTest::Amp, &report, 4).unwrap();
        assert_eq!(status.recovery.unwrap().result, description);
    }
}

#[test]
fn rejects_invalid_or_misplaced_recovery_payloads() {
    let mut report = reply(0x89, 4, FAILED, 179);
    report[7] = 1;
    report[8] = 2;
    for (index, value) in [
        (4, COMPLETE),
        (7, 0),
        (7, 2),
        (8, 0),
        (8, 10),
        (9, 102),
        (15, 1),
        (17, 2),
        (18, 1),
    ] {
        let mut invalid = report;
        invalid[index] = value;
        assert!(decode(HardwareTest::Amp, &invalid, 4).is_none());
    }
    report[1] = 0x88;
    assert!(decode(HardwareTest::Rail, &report, 4).is_none());
}
