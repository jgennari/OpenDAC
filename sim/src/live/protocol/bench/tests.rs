use super::*;
use echolab::bench::{Case, Plan};
use echolab::live::{Command, Report, serve};
use echolab::ui::Framebuffer;
use std::cell::Cell;

const IDLE: Status = Status {
    state: State::Idle,
    frames: 0,
    fault: 0,
    cleanup: 0,
    underruns: 0,
    run_id: 4,
};
const PLAYING: Status = Status {
    state: State::Playing,
    run_id: 5,
    ..IDLE
};

enum Step {
    Write(u16, Request),
    Read(Result<Report, &'static str>),
}

struct Script<'a>(Cell<&'a [Step]>);

impl Script<'_> {
    fn next(&self) -> &Step {
        let (step, remaining) = self.0.get().split_first().expect("unexpected HID call");
        self.0.set(remaining);
        step
    }
}

impl Transport for Script<'_> {
    fn set_report(&self, report: &Report) -> Result<(), &'static str> {
        let Step::Write(sequence, request) = *self.next() else {
            panic!("expected a feature report read");
        };
        assert_eq!(wire::decode(report), Some((sequence, request)));
        Ok(())
    }

    fn get_report(&self) -> Result<Report, &'static str> {
        let Step::Read(result) = *self.next() else {
            panic!("expected a feature report write");
        };
        result
    }
}

fn run() -> Request {
    Request::Run(Plan::new(&[Case::REFERENCE], 0).unwrap())
}

fn exchange(sequence: u16, request: Request, steps: &[Step]) -> Result<Status, String> {
    let mut session = Session::new(Script(Cell::new(steps)), sequence);
    let result = session.bench(request);
    assert!(session.transport.0.get().is_empty());
    result
}

#[test]
fn bench_run_checks_status_then_uploads_one_plan() {
    let run = run();
    assert_eq!(
        exchange(
            u16::MAX,
            run,
            &[
                Step::Write(u16::MAX, Request::Status),
                Step::Read(Ok(wire::reply(u16::MAX, IDLE))),
                Step::Write(0, run),
                Step::Read(Ok(wire::reply(0, PLAYING))),
            ],
        ),
        Ok(PLAYING)
    );
}

#[test]
fn bench_run_requires_a_current_bench_reply_and_an_inactive_device() {
    let legacy_reply = serve(
        &echolab::live::request(1, Command::Status),
        &Framebuffer::default(),
        0,
        0,
    )
    .0;
    let fault = Status {
        state: State::Fault,
        fault: 1,
        ..IDLE
    };
    let cleanup_error = Status {
        state: State::Complete,
        cleanup: 1,
        ..IDLE
    };
    for reply in [
        legacy_reply,
        wire::reply(0, IDLE),
        wire::reply(1, PLAYING),
        wire::reply(1, fault),
        wire::reply(1, cleanup_error),
    ] {
        assert!(
            exchange(
                1,
                run(),
                &[Step::Write(1, Request::Status), Step::Read(Ok(reply))],
            )
            .is_err()
        );
    }
}

#[test]
fn bench_run_does_not_retry_after_a_lost_acknowledgement() {
    let run = run();
    assert!(
        exchange(
            1,
            run,
            &[
                Step::Write(1, Request::Status),
                Step::Read(Ok(wire::reply(1, IDLE))),
                Step::Write(2, run),
                Step::Read(Err("read failed")),
            ],
        )
        .is_err()
    );
}

#[test]
fn bench_status_and_stop_each_use_one_exchange() {
    let completed = Status {
        state: State::Complete,
        frames: 96000,
        fault: 0,
        cleanup: 1,
        underruns: 2,
        run_id: 5,
    };
    for request in [Request::Status, Request::Stop] {
        assert_eq!(
            exchange(
                1,
                request,
                &[
                    Step::Write(1, request),
                    Step::Read(Ok(wire::reply(1, completed))),
                ],
            ),
            Ok(completed)
        );
    }
}

#[test]
fn session_upload_requires_the_observed_status_to_survive_preflight() {
    let request = Request::Resume(Plan::new(&[Case::REFERENCE], 0).unwrap(), IDLE.run_id);
    let muted = Status {
        state: State::Muted,
        frames: 1200,
        ..IDLE
    };
    let complete = Status {
        state: State::Complete,
        ..muted
    };
    for next in [muted, complete] {
        let mut steps = vec![
            Step::Write(1, Request::Status),
            Step::Read(Ok(wire::reply(1, muted))),
            Step::Write(2, Request::Status),
            Step::Read(Ok(wire::reply(2, next))),
        ];
        if next == muted {
            steps.extend([
                Step::Write(3, request),
                Step::Read(Ok(wire::reply(3, PLAYING))),
            ]);
        }
        let mut session = Session::new(Script(Cell::new(&steps)), 1);
        assert_eq!(session.bench(Request::Status), Ok(muted));
        assert_eq!(session.bench(request).is_ok(), next == muted);
        assert!(session.transport.0.get().is_empty());
    }
}
