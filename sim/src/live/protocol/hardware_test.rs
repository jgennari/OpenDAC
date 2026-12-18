use super::{Session, Transport};
use crate::live::HardwareTest;
use echolab::live::{REPORT_LEN, Report};
use std::fmt;
use std::time::{Duration, Instant};

const IDLE: u8 = 0;
const QUEUED: u8 = 1;
const RUNNING: u8 = 2;
const COMPLETE: u8 = 4;
const FAILED: u8 = 5;
const RECOVERY_VERSION: u8 = 1;
const POLL_INTERVAL: Duration = Duration::from_millis(25);
const AMP_FIRST_POLL_DELAY: Duration = Duration::from_millis(750);
const TONE_FIRST_POLL_DELAY: Duration = Duration::from_millis(3500);

impl HardwareTest {
    fn opcode(self) -> u8 {
        match self {
            Self::Rail => 0x08,
            Self::Amp => 0x09,
            Self::Tone => 10,
        }
    }

    fn start_token(self) -> &'static [u8; 12] {
        match self {
            Self::Rail => b"EchoLab Rail",
            Self::Amp => b"EchoLab Amps",
            Self::Tone => b"EchoLab 18dB",
        }
    }

    fn first_poll_delay(self) -> Duration {
        match self {
            Self::Rail => POLL_INTERVAL,
            Self::Amp => AMP_FIRST_POLL_DELAY,
            Self::Tone => TONE_FIRST_POLL_DELAY,
        }
    }

    pub(in crate::live) fn timeout(self) -> String {
        format!("OpenDAC Live {} command timed out", self.name())
    }

    fn check_deadline(self, deadline: Instant) -> Result<(), Failure> {
        if Instant::now() >= deadline {
            return Err(self.timeout().into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::live) struct Status {
    pub(in crate::live) state: u8,
    pub(in crate::live) error: u8,
    observed: Option<u8>,
    recovery: Option<Recovery>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Recovery {
    result_code: u8,
    result: &'static str,
    irq1_count: u8,
    irq1_first: u8,
    irq1_last: u8,
    irq1_or: u8,
    b6_readback: u8,
    f6_readback: u8,
    finish_receiver_error: u8,
    irq2: u8,
    irq2_read_failed: u8,
}

impl Recovery {
    fn decode(report: &Report) -> Option<Self> {
        let [
            result_code,
            irq1_count,
            irq1_first,
            irq1_last,
            irq1_or,
            b6_readback,
            f6_readback,
            finish_receiver_error,
            irq2,
            irq2_read_failed,
        ] = report[8..18].try_into().ok()?;
        let result = match result_code {
            1 => "baseline_failed",
            2 => "timeout",
            3 => "status_read_failure",
            4 => "clock_fault",
            5 => "b6_read_error",
            6 => "b6_mismatch",
            7 => "f6_read_error",
            8 => "f6_mismatch",
            9 => "f6_confirmed",
            _ => return None,
        };
        if irq1_count > 101 || !matches!(finish_receiver_error, 0 | 26) || irq2_read_failed > 1 {
            return None;
        }
        Some(Self {
            result_code,
            result,
            irq1_count,
            irq1_first,
            irq1_last,
            irq1_or,
            b6_readback,
            f6_readback,
            finish_receiver_error,
            irq2,
            irq2_read_failed,
        })
    }

    fn json(self, output: &mut String) {
        use std::fmt::Write;

        let Self {
            result_code,
            result,
            irq1_count,
            irq1_first,
            irq1_last,
            irq1_or,
            b6_readback,
            f6_readback,
            finish_receiver_error,
            irq2,
            irq2_read_failed,
        } = self;
        write!(
            output,
            concat!(
                r#","recovery":{{"version":{},"result_code":{},"result":"{}","#,
                r#""irq1_count":{},"irq1_first":{},"irq1_last":{},"irq1_or":{},"#,
                r#""b6_readback":{},"f6_readback":{},"finish_receiver_error":{},"#,
                r#""irq2":{},"irq2_read_failed":{}}}"#,
            ),
            RECOVERY_VERSION,
            result_code,
            result,
            irq1_count,
            irq1_first,
            irq1_last,
            irq1_or,
            b6_readback,
            f6_readback,
            finish_receiver_error,
            irq2,
            irq2_read_failed,
        )
        .unwrap();
    }
}

impl Status {
    pub(in crate::live) fn json(self) -> String {
        use std::fmt::Write;

        let Self {
            state,
            error,
            observed,
            recovery,
        } = self;
        let mut output = format!(r#"{{"state":{state},"error":{error}"#);
        if let Some(byte) = observed {
            write!(output, r#","observed":{byte}"#).unwrap();
        }
        if let Some(recovery) = recovery {
            recovery.json(&mut output);
        }
        output.push('}');
        output
    }

    fn require(self, state: u8, message: fmt::Arguments<'_>) -> Result<(), Failure> {
        if self.state == state && self.error == 0 {
            return Ok(());
        }
        Err(Failure {
            message: message.to_string(),
            status: Some(self),
        })
    }
}

#[derive(Debug)]
pub(in crate::live) struct Failure {
    pub(in crate::live) message: String,
    pub(in crate::live) status: Option<Status>,
}

impl From<&'static str> for Failure {
    fn from(message: &'static str) -> Self {
        Self::from(String::from(message))
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self {
            message,
            status: None,
        }
    }
}

fn request(test: HardwareTest, sequence: u16, start: bool) -> Report {
    let [lo, hi] = sequence.to_le_bytes();
    let mut report = [0; REPORT_LEN];
    report[..5].copy_from_slice(&[1, test.opcode(), lo, hi, u8::from(start)]);
    if start {
        let token = test.start_token();
        report[5..5 + token.len()].copy_from_slice(token);
    }
    report
}

fn decode(test: HardwareTest, report: &Report, sequence: u16) -> Option<Status> {
    let [lo, hi] = sequence.to_le_bytes();
    let [state, error] = [report[4], report[5]];
    let diagnostic_failure =
        matches!(test, HardwareTest::Amp | HardwareTest::Tone) && state == FAILED;
    let detail = diagnostic_failure && (42..=54).contains(&(error & 0x7f));
    let recovery_reply = diagnostic_failure && report[7] == RECOVERY_VERSION;
    let padding = if recovery_reply { 18 } else { 7 };
    if report[..4] != [1, test.opcode() | 0x80, lo, hi]
        || !matches!(state, IDLE | QUEUED | RUNNING | COMPLETE | FAILED)
        || (!detail && report[6] != 0)
        || (!recovery_reply && report[7] != 0)
        || report[padding..].iter().any(|&byte| byte != 0)
    {
        return None;
    }
    Some(Status {
        state,
        error,
        observed: detail.then_some(report[6]),
        recovery: if recovery_reply {
            Some(Recovery::decode(report)?)
        } else {
            None
        },
    })
}

fn wait_to_poll(delay: Duration, deadline: Instant) {
    std::thread::sleep(delay.min(deadline.saturating_duration_since(Instant::now())));
}

impl<T: Transport> Session<T> {
    pub(in crate::live) fn hardware_test(
        &mut self,
        test: HardwareTest,
        once: bool,
        deadline: Instant,
    ) -> Result<Status, Failure> {
        let status = self.hardware_test_status(test, deadline)?;
        if !once {
            return Ok(status);
        }
        let name = test.name();
        status.require(
            IDLE,
            format_args!("OpenDAC Live {name} test must be idle before start"),
        )?;

        test.check_deadline(deadline)?;
        // A failed or ambiguous start exchange must never send another start.
        let ack = self.exchange_hardware_test(test, true)?;
        test.check_deadline(deadline)?;
        ack.require(
            QUEUED,
            format_args!("OpenDAC Live did not acknowledge the {name} start as queued"),
        )?;

        // Allow the firmware to run before sending the first status poll.
        wait_to_poll(test.first_poll_delay(), deadline);
        loop {
            let status = self.hardware_test_status(test, deadline)?;
            if status.error != 0 || !matches!(status.state, QUEUED | RUNNING) {
                status.require(
                    COMPLETE,
                    format_args!("OpenDAC Live {name} test did not complete successfully"),
                )?;
                return Ok(status);
            }
            wait_to_poll(POLL_INTERVAL, deadline);
        }
    }

    fn hardware_test_status(
        &mut self,
        test: HardwareTest,
        deadline: Instant,
    ) -> Result<Status, Failure> {
        loop {
            test.check_deadline(deadline)?;
            let status = self.exchange_hardware_test(test, false);
            test.check_deadline(deadline)?;
            match status {
                Ok(status) => return Ok(status),
                Err(error) if matches!(test, HardwareTest::Tone) => return Err(error.into()),
                Err(_) => {}
            }
            // USB may be temporarily busy during the test. Status is read-only.
            wait_to_poll(POLL_INTERVAL, deadline);
        }
    }

    fn exchange_hardware_test(
        &mut self,
        test: HardwareTest,
        start: bool,
    ) -> Result<Status, &'static str> {
        let encode = |seq| request(test, seq, start);
        let decode = |report: &Report, seq| decode(test, report, seq);
        if matches!(test, HardwareTest::Tone) {
            self.exchange_report_with_reads(encode, decode, 1)
        } else {
            self.exchange_report(encode, decode)
        }
    }
}

#[cfg(test)]
mod tests;
