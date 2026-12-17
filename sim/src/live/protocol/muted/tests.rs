use super::*;
use echolab::live::{REPORT_LEN, Report, diagnostic, muted};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

struct Fake {
    replies: RefCell<VecDeque<Status>>,
    requests: RefCell<Vec<Report>>,
    response: Cell<Report>,
    authenticate: bool,
}

impl Fake {
    fn new(replies: impl IntoIterator<Item = Status>) -> Self {
        Self {
            replies: RefCell::new(replies.into_iter().collect()),
            requests: RefCell::default(),
            response: Cell::new([0; REPORT_LEN]),
            authenticate: true,
        }
    }

    fn run(&self, stop: bool) -> Result<Status, String> {
        Session::new(self, 7).muted_check(stop, Instant::now() + Duration::from_secs(5))
    }
}

impl Transport for &Fake {
    fn set_report(&self, report: &Report) -> Result<(), &'static str> {
        self.requests.borrow_mut().push(*report);
        let response = if muted::parse(report).is_some() {
            muted::response(report, self.replies.borrow_mut().pop_front().unwrap())
        } else if self.authenticate {
            diagnostic::response(report, diagnostic::Diagnostics::default())
                .unwrap()
                .0
        } else {
            [0; REPORT_LEN]
        };
        self.response.set(response);
        Ok(())
    }

    fn get_report(&self) -> Result<Report, &'static str> {
        Ok(self.response.get())
    }
}

fn status(state: u8, frames: u32) -> Status {
    Status {
        state,
        frames,
        ..Status::default()
    }
}

#[test]
fn authenticates_starts_once_and_requires_running_progress() {
    let complete = status(COMPLETE, PROOF_FRAMES);
    let device = Fake::new([
        status(QUEUED, 0),
        status(RUNNING, 4_800),
        status(RUNNING, 9_600),
        complete,
    ]);
    assert_eq!(device.run(false), Ok(complete));
    assert_eq!(
        *device.requests.borrow(),
        [
            diagnostic::request(7),
            request(8, Command::Start),
            request(9, Command::Status),
            request(10, Command::Status),
            request(11, Command::Status),
        ],
    );
    assert_eq!(
        json(complete),
        r#"{"state":4,"error":0,"frames":144000,"flags":[0,0,0,0]}"#
    );
}

#[test]
fn rejects_missing_progress_short_run_and_codec_flags() {
    for (second_running, final_status) in [
        (4_800, status(COMPLETE, PROOF_FRAMES)),
        (9_600, status(COMPLETE, PROOF_FRAMES - 1)),
        (
            9_600,
            Status {
                flags: [0, 0, 8, 0],
                ..status(COMPLETE, PROOF_FRAMES)
            },
        ),
    ] {
        let device = Fake::new([
            status(QUEUED, 0),
            status(RUNNING, 4_800),
            status(RUNNING, second_running),
            final_status,
        ]);
        assert!(device.run(false).unwrap_err().contains("failed validation"));
    }
}

#[test]
fn preserves_firmware_failure_details() {
    let device = Fake::new([
        status(QUEUED, 0),
        Status {
            error: 26,
            ..status(FAILED, 4_800)
        },
    ]);
    assert!(
        device
            .run(false)
            .unwrap_err()
            .contains(r#""error":26,"frames":4800"#)
    );
}

#[test]
fn rejects_start_when_a_proof_is_already_running() {
    let device = Fake::new([status(RUNNING, 4_800)]);
    assert!(
        device
            .run(false)
            .unwrap_err()
            .contains("rejected muted Start")
    );
    assert_eq!(device.requests.borrow().len(), 2);
}

#[test]
fn stop_waits_for_cleanup_and_accepts_a_partial_run() {
    let complete = status(COMPLETE, 5_280);
    let device = Fake::new([status(STOPPING, 4_800), complete]);
    assert_eq!(device.run(true), Ok(complete));
    assert_eq!(
        *device.requests.borrow(),
        [
            diagnostic::request(7),
            request(8, Command::Stop),
            request(9, Command::Status)
        ],
    );
}

#[test]
fn neither_command_writes_without_a_valid_handshake() {
    for stop in [false, true] {
        let device = Fake {
            authenticate: false,
            ..Fake::new([])
        };
        assert_eq!(
            device.run(stop),
            Err("EchoLab Live sent an invalid USB reply".into())
        );
        assert_eq!(*device.requests.borrow(), [diagnostic::request(7)]);
    }
}

#[test]
fn deadline_expires_without_replaying_start() {
    let device = Fake::new([status(QUEUED, 0)]);
    let mut session = Session::new(&device, 7);
    assert_eq!(
        session.muted_check(false, Instant::now() + Duration::from_millis(50)),
        Err(TIMEOUT.into())
    );
    assert_eq!(
        *device.requests.borrow(),
        [diagnostic::request(7), request(8, Command::Start)]
    );
}
