//! Read-only Live HID qualification trace.

use super::protocol::{Session, Transport};
use super::worker;
use opendac::device_protocol::{self, Report, crash, diagnostic, power};
use std::io::{self, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(100);

pub(super) fn run(duration: Duration) -> Result<(), Box<dyn std::error::Error>> {
    // HID feature calls are synchronous. Bound the CLI if a call stalls.
    let (send, receive) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("opendac-device-qualify".into())
        .spawn(move || {
            let result = worker::open().map_err(io::Error::other).and_then(|device| {
                capture(&mut Session::new(device, 1), &mut io::stdout().lock(), || {
                    eprintln!(
                        "Sampling for {} seconds. Start playback on the Nano now. Stop before the window ends to capture idle stack watermarks.",
                        duration.as_secs()
                    );
                    let deadline = Instant::now() + duration;
                    let mut next = Instant::now() + POLL_INTERVAL;
                    move || {
                        let now = Instant::now();
                        if now >= deadline {
                            return false;
                        }
                        std::thread::sleep(next.min(deadline).saturating_duration_since(now));
                        next = Instant::now() + POLL_INTERVAL;
                        true
                    }
                })
            });
            let _ = send.send(result);
        })?;
    receive
        .recv_timeout(duration + Duration::from_secs(5))
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => "OpenDAC Nano qualification capture timed out",
            mpsc::RecvTimeoutError::Disconnected => {
                "OpenDAC Nano qualification capture stopped unexpectedly"
            }
        })??;
    Ok(())
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum Query {
    Health = 0x04,
    Crash = crash::READ,
    Power = power::OPCODE,
    Route = 0x15,
    Native = 0x14,
    Metrics = 0x21,
    Peq = 0x25,
    Stacks = 0x11,
}

impl Query {
    fn request(self, seq: u16) -> Report {
        match self {
            Self::Health => diagnostic::request(seq),
            Self::Crash => crash::request(seq, crash::Operation::Read),
            Self::Power => power::request(seq, power::Command::Status),
            _ => {
                let mut report = [0; device_protocol::REPORT_LEN];
                let [lo, hi] = seq.to_le_bytes();
                report[..4].copy_from_slice(&[1, self as u8, lo, hi]);
                report[4] = match self {
                    Self::Route => 0xff, // Read the route without changing it.
                    Self::Stacks => 1,   // Keep both stack watermarks.
                    _ => 0,
                };
                report
            }
        }
    }

    fn decode(self, report: &Report, seq: u16) -> Option<Option<Report>> {
        if device_protocol::reply(report, seq) == Some(device_protocol::Reply::Error) {
            match self {
                Self::Metrics => return Some(None),
                // Keep the explicit rejection so old PRF1 sequence gaps stay unambiguous.
                Self::Peq => return Some(Some(*report)),
                _ => {}
            }
        }
        let [lo, hi] = seq.to_le_bytes();
        if report[..4] != [1, self as u8 | 0x80, lo, hi] {
            return None;
        }
        let signature = &report[4..8];
        let zero_padding = |start| report[start..].iter().all(|&byte| byte == 0);
        let valid = match self {
            Self::Health => diagnostic::decode(report, seq).is_some(),
            Self::Crash => crash::decode(report, seq, crash::Operation::Read).is_some(),
            Self::Power => {
                signature == b"PWR1"
                    && report[8] <= power::Stage::Quiesced as u8
                    && report[9] <= 1
                    && zero_padding(10)
            }
            Self::Route => {
                signature == b"NTC1" && report[8] <= 2 && report[9] == 0 && zero_padding(10)
            }
            Self::Native => signature == b"NTV1",
            Self::Metrics => signature == b"PRF1" && zero_padding(24),
            Self::Peq => signature == b"PEQ1",
            Self::Stacks => signature == b"SD01",
        };
        valid.then_some(Some(*report))
    }

    fn record(
        self,
        session: &mut Session<impl Transport>,
        output: &mut impl Write,
        started: Instant,
    ) -> io::Result<Option<Report>> {
        let reply = session
            .exchange_report(
                |seq| self.request(seq),
                |report, seq| self.decode(report, seq),
            )
            .map_err(|error| io::Error::other(format!("request 0x{:02x}: {error}", self as u8)))?;
        if let Some(report) = reply {
            let mut hex = String::with_capacity(report.len() * 2);
            for byte in report {
                use std::fmt::Write as _;
                write!(hex, "{byte:02x}").unwrap();
            }
            writeln!(output, "{} {hex}", started.elapsed().as_millis())?;
            output.flush()?;
        }
        Ok(reply)
    }
}

fn capture<Wait: FnMut() -> bool>(
    session: &mut Session<impl Transport>,
    output: &mut impl Write,
    begin_sampling: impl FnOnce() -> Wait,
) -> io::Result<()> {
    let started = Instant::now();
    for query in [Query::Health, Query::Crash, Query::Power, Query::Route] {
        query.record(session, output, started)?;
    }
    let mut wait_for_next = begin_sampling();
    let final_sample = loop {
        let sample = Query::Native.record(session, output, started)?.unwrap();
        if !wait_for_next() {
            break sample;
        }
    };
    Query::Metrics.record(session, output, started)?;
    Query::Peq.record(session, output, started)?;
    let phase = u32::from_le_bytes(final_sample[8..12].try_into().unwrap());
    // Idle and terminal success/failure phases permit an idle-only stack query.
    if matches!(phase, 0 | 4 | 5) {
        Query::Stacks.record(session, output, started)?;
    }
    for query in [Query::Health, Query::Crash, Query::Power] {
        query.record(session, output, started)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
