extern crate std;

use super::*;
use std::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Isolation,
    Transfer(Transfer),
    Receive(u8),
    Wait(u32),
}

use Step::{Isolation, Receive, Wait};

const fn select(page: u8, offset: u8) -> Step {
    Step::Transfer(Transfer::Select([page, 0, offset, 1]))
}

const fn write(page: u8, offset: u8, value: u8) -> Step {
    Step::Transfer(Transfer::Write([page, 0, offset, 1, value]))
}

// Typical Nano PCM register values. The first status read clears an old event.
const BEFORE_POLL: &[Step] = &[
    Isolation,
    select(1, 0),
    Receive(0x43),
    select(1, 1),
    Receive(0x13),
    select(1, 2),
    Receive(0x1f),
    select(2, 0),
    Receive(0xa6),
    write(1, 0x10, 0x99),
    write(8, 0x46, 0x21),
    select(9, 3),
    Receive(0xac),
    write(9, 3, 0xaf),
    select(9, 3),
    Receive(0xaf),
    Wait(150_000),
    select(15, 0x10),
    Receive(0x87),
    write(15, 0x10, 0x86),
    select(15, 0x10),
    Receive(0x86),
    select(15, 0),
    Receive(0x11),
    select(15, 0),
    Receive(0x10),
    select(9, 3),
    Receive(0xaf),
    select(2, 0),
    Receive(0xa6),
    write(2, 0, 0xb6),
    select(2, 0),
    Receive(0xb6),
    Wait(8_000),
];

const AFTER_POLL: &[Step] = &[
    select(9, 3),
    Receive(0xaf),
    select(2, 0),
    Receive(0xb6),
    write(2, 0, 0xf6),
    select(2, 0),
    Receive(0xf6),
    write(15, 0x10, 0x87),
    select(15, 0x10),
    Receive(0x87),
];

struct Script<'a> {
    steps: &'a [Step],
    next: usize,
    fail_at: Option<usize>,
}

impl Script<'_> {
    fn step(&mut self) -> Result<Step, usize> {
        let index = self.next;
        let step = self.steps[index];
        self.next += 1;
        if self.fail_at == Some(index) {
            return Err(index);
        }
        Ok(step)
    }
}

impl Io for Script<'_> {
    type Error = usize;

    fn verify_output_isolated(&mut self) -> Result<(), usize> {
        assert_eq!(self.step()?, Isolation);
        Ok(())
    }

    fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), usize> {
        assert_eq!(address, 0x33);
        let expected: &[u8] = match &self.steps[self.next] {
            Step::Transfer(Transfer::Select(bytes)) => bytes,
            Step::Transfer(Transfer::Write(bytes)) => bytes,
            step => panic!("unexpected write at {step:?}"),
        };
        assert_eq!(bytes, expected);
        self.step()?;
        Ok(())
    }

    fn read_one(&mut self, address: u8) -> Result<u8, usize> {
        assert_eq!(address, 0x33);
        assert!(matches!(self.steps[self.next], Receive(_)));
        match self.step()? {
            Receive(value) => Ok(value),
            _ => unreachable!(),
        }
    }

    fn wait_us(&mut self, minimum_us: u32) -> Result<(), usize> {
        assert_eq!(self.steps[self.next], Wait(minimum_us));
        self.step()?;
        Ok(())
    }
}

fn executor(steps: &[Step], fail_at: Option<usize>) -> Shutdown<Script<'_>> {
    Shutdown::new(Script {
        steps,
        next: 0,
        fail_at,
    })
}

fn polled(pending: usize, last: u8) -> Vec<Step> {
    let mut steps = BEFORE_POLL.to_vec();
    for _ in 0..pending {
        steps.extend([select(15, 0), Receive(0x10), Wait(1_000)]);
    }
    steps.extend([select(15, 0), Receive(last)]);
    steps
}

fn expect_fault(steps: &[Step], error: Error<usize>) {
    let mut shutdown = executor(steps, None);
    assert_eq!(shutdown.run(), Err(error));
    assert_eq!(shutdown.state(), State::Fault);
    assert_eq!(shutdown.run(), Err(Error::InvalidState(State::Fault)));
    assert_eq!(shutdown.io.next, steps.len());
}

#[test]
fn orders_codec_shutdown_and_accepts_first_and_last_poll_samples() {
    for pending in [0, 1, 100] {
        let mut steps = polled(pending, 0x11);
        steps.extend_from_slice(AFTER_POLL);
        let mut shutdown = executor(&steps, None);
        assert_eq!(shutdown.state(), State::Ready);
        assert_eq!(shutdown.progress(), Progress::Unverified);
        assert_eq!(shutdown.run(), Ok(()));
        assert_eq!(shutdown.state(), State::PcmDown);
        assert_eq!(shutdown.progress(), Progress::AspDown);
        assert_eq!(shutdown.run(), Err(Error::InvalidState(State::PcmDown)));
        assert_eq!(shutdown.io.next, steps.len());
    }
}

#[test]
fn every_failed_operation_latches_fault_and_stops_io() {
    let mut steps = polled(1, 0x11);
    steps.extend_from_slice(AFTER_POLL);
    for (index, &step) in steps.iter().enumerate() {
        let mut shutdown = executor(&steps[..=index], Some(index));
        let error = match step {
            Isolation => Error::Isolation(index),
            Wait(minimum_us) => Error::Wait {
                minimum_us,
                source: index,
            },
            Step::Transfer(transfer) => Error::Bus {
                transfer,
                source: index,
            },
            Receive(_) => Error::Bus {
                transfer: Transfer::ReadOne,
                source: index,
            },
        };
        assert_eq!(shutdown.run(), Err(error));
        assert_eq!(shutdown.state(), State::Fault);
        let progress = match index {
            0 => Progress::Unverified,
            1..=16 => Progress::Isolated,
            // The final seven operations start with the HP power readback byte.
            index if index <= steps.len() - 7 => Progress::MuteSettled,
            index if index <= steps.len() - 4 => Progress::HeadphonesDown,
            _ => Progress::AspDown,
        };
        assert_eq!(shutdown.progress(), progress);
        assert_eq!(shutdown.run(), Err(Error::InvalidState(State::Fault)));
        assert_eq!(shutdown.io.next, index + 1);
    }
}

#[test]
fn rejects_stale_status_clock_errors_and_poll_exhaustion() {
    // The second baseline read must be clear of PDN_DONE.
    for (index, status, error) in [
        (23, 0x18, Error::ClockFault(0x18)),
        (25, 0x11, Error::StalePdnDone),
        (25, 0x12, Error::ClockFault(0x12)),
    ] {
        let mut steps = BEFORE_POLL[..=index].to_vec();
        assert!(matches!(steps[index], Receive(_)));
        steps[index] = Receive(status);
        expect_fault(&steps, error);
    }
    expect_fault(&polled(1, 0x19), Error::ClockFault(0x19));
    expect_fault(&polled(1, 0x13), Error::ClockFault(0x13));
    expect_fault(&polled(100, 0x10), Error::PdnDoneTimeout);
}

#[test]
fn verifies_id_running_power_and_documented_writes() {
    let mut steps = polled(0, 0x11);
    steps.extend_from_slice(AFTER_POLL);
    for (index, register, mask, expected, actual) in [
        (2, 0x010000, 0xff, 0x43, 0x42),
        (8, 0x020000, 0xf0, 0xa0, 0xf6),
        (8, 0x020000, 0xf0, 0xa0, 0x26),
        (15, 0x090003, 0xff, 0xaf, 0xac),
        (21, 0x0f0010, 0xff, 0x86, 0x87),
        (27, 0x090003, 0x03, 0x03, 0xae),
        (29, 0x020000, 0xff, 0xa6, 0xfe),
        (32, 0x020000, 0xff, 0xb6, 0xa6),
        (37, 0x090003, 0x03, 0x03, 0xae),
        (39, 0x020000, 0xff, 0xb6, 0xa6),
        (42, 0x020000, 0xff, 0xf6, 0xb6),
        (45, 0x0f0010, 0xff, 0x87, 0x86),
    ] {
        let mut prefix = steps[..=index].to_vec();
        let Receive(original) = prefix[index] else {
            panic!("expected readback at step {index}");
        };
        assert_eq!(original & mask, expected);
        prefix[index] = Receive(actual);
        expect_fault(
            &prefix,
            Error::RegisterMismatch {
                register,
                mask,
                expected,
                actual,
            },
        );
    }
}
