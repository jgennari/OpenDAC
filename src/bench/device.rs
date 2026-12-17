//! Foreground ownership and wire status for the scope-only bench.
use crate::bench::{
    Plan,
    wire::{self, Request, State, Status},
};
use crate::live::Report;

pub const SESSION_LIMIT: usize = 8;

pub struct Bench {
    pub pending: Option<Plan>,
    pub status: Status,
    pub stop: bool,
    // Zero for a one-shot. A later pending plan still owns a powered rail.
    runs: u8,
    muted_at: u64,
}

impl Bench {
    pub fn new(ready: bool) -> Self {
        Self {
            pending: None,
            status: Status {
                state: if ready { State::Idle } else { State::Fault },
                frames: 0,
                fault: u8::from(!ready),
                cleanup: 0,
                underruns: 0,
                run_id: 0,
            },
            stop: false,
            runs: 0,
            muted_at: 0,
        }
    }

    pub fn reply(&mut self, report: &Report, allowed: bool) -> Option<Report> {
        let (seq, request) = wire::decode(report)?;
        Some(wire::reply(seq, self.request(request, allowed)))
    }

    /// Both physical controls and HID uploads claim the same playback slot.
    pub fn request(&mut self, request: Request, allowed: bool) -> Status {
        match request {
            Request::Run(plan) | Request::Session(plan) | Request::Resume(plan, _)
                if allowed
                    && match request {
                        Request::Resume(_, id) => {
                            self.status.state == State::Muted && self.status.run_id == id
                        }
                        _ => matches!(
                            self.status.state,
                            State::Idle | State::Complete | State::Timed
                        ),
                    } =>
            {
                self.runs = if self.status.state == State::Muted {
                    self.runs + 1
                } else {
                    u8::from(matches!(request, Request::Session(_)))
                };
                self.status.state = State::Playing;
                self.status.frames = 0;
                self.status.run_id = self.status.run_id.wrapping_add(1);
                self.pending = Some(plan);
                self.stop = false;
            }
            Request::Run(_) | Request::Session(_) | Request::Resume(_, _) => {
                return Status {
                    state: State::Rejected,
                    ..self.status
                };
            }
            Request::Stop if matches!(self.status.state, State::Playing | State::Muted) => {
                self.cancel()
            }
            _ => {}
        }
        self.status
    }

    pub fn cancel(&mut self) {
        self.stop = true;
        if self.pending.take().is_some() && self.runs <= 1 {
            self.status.state = State::Complete;
        } else {
            self.status.state = State::Playing;
        }
    }

    /// Called only after verified remute and gain restore. Reserve time for
    /// the final bounded plan and teardown. Status reads never extend a lease.
    pub fn wait_muted(&mut self, now: u64, started: u64) {
        if self.pending.is_some() || self.stop {
            return;
        }
        if self.status.state != State::Muted {
            self.muted_at = now;
        }
        if !(1..SESSION_LIMIT).contains(&usize::from(self.runs))
            || now - started >= 27_000_000
            || now - self.muted_at >= 5_000_000
        {
            self.cancel();
        } else {
            self.status.state = State::Muted;
        }
    }

    pub fn finish(&mut self, result: Result<(), u8>, cleanup: u8) {
        self.pending = None;
        self.status.state = match result {
            Ok(()) => State::Complete,
            Err(code) => {
                self.status.fault = code & 0x7f;
                self.status.cleanup = match self.status.fault {
                    9 | 26 | 36 => self.status.fault,
                    _ if code & 0x80 != 0 => cleanup.max(1),
                    _ => 0,
                };
                self.status.underruns = u16::from(self.status.fault == 35);
                State::Fault
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::Case;

    fn send(b: &mut Bench, r: Request) -> State {
        wire::parse(&b.reply(&wire::encode(3, r), true).unwrap(), 3)
            .unwrap()
            .state
    }

    fn plan() -> Plan {
        Plan::new(&[Case::REFERENCE], 0).unwrap()
    }

    fn muted() -> Bench {
        let mut b = Bench::new(true);
        assert_eq!(send(&mut b, Request::Session(plan())), State::Playing);
        b.pending.take().unwrap();
        b.wait_muted(1_000_000, 0);
        assert_eq!(b.status.state, State::Muted);
        b
    }

    #[test]
    fn idle_timeout_cannot_be_renewed_by_status_or_stale_upload() {
        let mut b = muted();
        b.wait_muted(5_999_999, 0);
        assert_eq!(send(&mut b, Request::Status), State::Muted);
        let resume = Request::Resume(plan(), 1);
        assert_eq!(send(&mut b, Request::Resume(plan(), 0)), State::Rejected);
        b.wait_muted(6_000_000, 0);
        assert!(b.stop);
        assert_eq!(send(&mut b, resume), State::Rejected);
        b.finish(Ok(()), 0);
        assert_eq!(send(&mut b, resume), State::Rejected);
        assert_eq!(b.status.run_id, 1);
    }

    #[test]
    fn session_caps_are_independent() {
        let mut b = muted();
        for id in 1..8 {
            assert_eq!(send(&mut b, Request::Resume(plan(), id)), State::Playing);
            b.pending.take().unwrap();
            b.wait_muted(1_000_000 + u64::from(id) * 2_000_000, 0);
            assert_eq!(b.stop, id == 7);
        }
        assert_eq!(b.status.state, State::Playing);
        let mut b = muted();
        b.muted_at = 26_000_000;
        b.wait_muted(26_999_999, 0);
        assert!(!b.stop);
        b.wait_muted(27_000_000, 0);
        assert!(b.stop);
    }

    #[test]
    fn stop_during_pending_resume_owes_teardown() {
        let mut b = muted();
        assert_eq!(send(&mut b, Request::Resume(plan(), 1)), State::Playing);
        assert_eq!(send(&mut b, Request::Stop), State::Playing);
        assert!(b.pending.is_none() && b.stop);
        b.finish(Err(179), 26);
        assert_eq!(
            (b.status.state, b.status.fault, b.status.cleanup),
            (State::Fault, 51, 26)
        );
        assert_eq!(send(&mut b, Request::Session(plan())), State::Rejected);
    }
}
