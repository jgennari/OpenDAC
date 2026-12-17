use super::{Session, Transport};
use echolab::live::muted::{Command, Status, decode, request};
use std::time::{Duration, Instant};

const IDLE: u8 = 0;
const QUEUED: u8 = 1;
const RUNNING: u8 = 2;
const STOPPING: u8 = 3;
const COMPLETE: u8 = 4;
const FAILED: u8 = 5;
const PROOF_FRAMES: u32 = 144_000;
const POLL_INTERVAL: Duration = Duration::from_millis(100);
pub(in crate::live) const TIMEOUT: &str = "EchoLab Live muted command timed out";

pub(in crate::live) fn json(status: Status) -> String {
    let Status {
        state,
        error,
        frames,
        flags: [pre, on, run, end],
    } = status;
    format!(
        "{{\"state\":{state},\"error\":{error},\"frames\":{frames},\"flags\":[{pre},{on},{run},{end}]}}"
    )
}

fn check_deadline(deadline: Instant) -> Result<(), String> {
    if Instant::now() >= deadline {
        return Err(TIMEOUT.into());
    }
    Ok(())
}

impl<T: Transport> Session<T> {
    pub(in crate::live) fn muted_check(
        &mut self,
        stop: bool,
        deadline: Instant,
    ) -> Result<Status, String> {
        check_deadline(deadline)?;
        self.diagnostics()?;
        check_deadline(deadline)?;
        let command = if stop { Command::Stop } else { Command::Start };
        let mut next_poll = Instant::now() + POLL_INTERVAL;
        let mut status = self.muted_exchange(command)?;
        check_deadline(deadline)?;
        check_device_error(status)?;
        if !stop && status.state != QUEUED {
            return Err(format!(
                "EchoLab Live rejected muted Start ({})",
                json(status)
            ));
        }
        if stop && !matches!(status.state, IDLE | STOPPING | COMPLETE) {
            return Err(format!(
                "EchoLab Live rejected muted Stop ({})",
                json(status)
            ));
        }

        let mut last_frames = 0;
        let mut last_running_frames = None;
        let mut saw_progress = false;
        loop {
            if !stop && status.frames < last_frames {
                return Err(format!(
                    "EchoLab Live muted frame count regressed ({})",
                    json(status)
                ));
            }
            last_frames = status.frames;

            match status.state {
                IDLE if stop => return Ok(status),
                COMPLETE if stop => return Ok(status),
                COMPLETE => {
                    if !saw_progress || status.frames != PROOF_FRAMES || status.flags != [0; 4] {
                        return Err(format!(
                            "EchoLab Live muted proof failed validation (running progress: {saw_progress}, expected {PROOF_FRAMES} frames and clear flags, got {})",
                            json(status)
                        ));
                    }
                    return Ok(status);
                }
                RUNNING => {
                    saw_progress |= last_running_frames.is_some_and(|last| status.frames > last);
                    last_running_frames = Some(status.frames);
                }
                QUEUED | STOPPING => {}
                _ => {
                    return Err(format!(
                        "EchoLab Live sent an unexpected muted state ({})",
                        json(status)
                    ));
                }
            }

            std::thread::sleep(
                next_poll
                    .min(deadline)
                    .saturating_duration_since(Instant::now()),
            );
            check_deadline(deadline)?;
            next_poll = Instant::now() + POLL_INTERVAL;
            status = self.muted_exchange(Command::Status)?;
            check_deadline(deadline)?;
            check_device_error(status)?;
        }
    }

    fn muted_exchange(&mut self, command: Command) -> Result<Status, &'static str> {
        self.exchange_report(|seq| request(seq, command), decode)
    }
}

fn check_device_error(status: Status) -> Result<(), String> {
    if status.state == FAILED || status.error != 0 {
        return Err(format!(
            "EchoLab Live reported a muted command failure ({})",
            json(status)
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
