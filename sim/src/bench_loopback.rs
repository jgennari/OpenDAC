//! Exercise both ends of the firmware protocol without opening USB or audio.
use echolab::bench::{
    device::Bench,
    render::Renderer,
    wire::{self, Request, State, Status},
};

pub(crate) struct Loopback {
    device: Bench,
    seq: u16,
    timeout: bool,
    pcm: Option<Renderer>,
    now_us: u64,
    session_start: Option<u64>,
}

impl Loopback {
    pub(crate) fn new(timeout: bool) -> Self {
        Self {
            device: Bench::new(true),
            seq: 0,
            timeout,
            pcm: None,
            now_us: 0,
            session_start: None,
        }
    }

    pub(crate) fn exchange(&mut self, request: Request) -> Result<Status, String> {
        self.seq = self.seq.wrapping_add(1);
        let report = wire::encode(self.seq, request);
        if request == Request::Status {
            self.now_us += 50_000;
            match self.device.status.state {
                State::Playing => self.advance(),
                State::Muted => self.device.wait_muted(
                    self.now_us,
                    self.session_start.expect("muted without a session"),
                ),
                _ => {}
            }
        }
        let before = self.device.status.state;
        let response = self
            .device
            .reply(&report, true)
            .ok_or("malformed loopback command")?;
        let status = wire::parse(&response, self.seq).ok_or("malformed loopback reply")?;
        if status.state == State::Playing
            && matches!(before, State::Idle | State::Complete | State::Timed)
        {
            self.session_start = matches!(request, Request::Session(_)).then_some(self.now_us);
        }
        Ok(status)
    }

    // 50 ms of PCM per host poll, with no real-time sleep or emulated electronics.
    fn advance(&mut self) {
        if self.device.stop {
            self.finish();
            return;
        }
        if let Some(plan) = self.device.pending.take() {
            self.pcm = Some(Renderer::new(plan));
        }
        let renderer = self.pcm.as_mut().expect("playing without a plan");
        for _ in 0..echolab::SAMPLE_RATE / 20 {
            if renderer.next_frame().is_none() {
                self.pcm = None;
                if let Some(started) = self.session_start {
                    self.device.wait_muted(self.now_us, started);
                } else {
                    self.finish();
                }
                return;
            }
            self.device.status.frames = renderer.frames_sent();
        }
    }

    fn finish(&mut self) {
        if self.timeout {
            // Mirror the observed PDN_DONE timeout and unconfirmed cleanup.
            self.device.finish(Err(51 | 0x80), 26);
        } else {
            self.device.finish(Ok(()), 0);
        }
        self.pcm = None;
        self.session_start = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echolab::bench::{Case, Plan};
    #[test]
    fn queued_and_active_cancellation_behave_differently() {
        let mut dev = Loopback::new(false);
        let run = Request::Run(Plan::new(&[Case::REFERENCE], 0).unwrap());
        let mut send = |request| dev.exchange(request).unwrap();
        assert_eq!(send(run).state, State::Playing);
        assert_eq!(send(run).state, State::Rejected);
        assert_eq!(send(Request::Stop).state, State::Complete);
        assert_eq!(send(Request::Status).frames, 0);
        assert_eq!(send(run).run_id, 2);
        assert_eq!(send(Request::Status).frames, 2400);
        assert_eq!(send(Request::Stop).state, State::Playing);
        let stopped = send(Request::Status);
        assert_eq!((stopped.state, stopped.frames), (State::Complete, 2400));
    }

    #[test]
    fn powered_expiry_cleans_up_and_surfaces_a_shutdown_fault() {
        let plan = Plan::new(
            &[Case {
                ms: 25,
                ..Case::REFERENCE
            }],
            0,
        )
        .unwrap();
        let mut dev = Loopback::new(true);
        assert_eq!(
            dev.exchange(Request::Session(plan)).unwrap().state,
            State::Playing
        );
        let first = dev.exchange(Request::Status).unwrap();
        assert_eq!(
            (first.state, first.run_id, first.frames),
            (State::Muted, 1, plan.frames())
        );
        assert_eq!(
            dev.exchange(Request::Run(plan)).unwrap().state,
            State::Rejected
        );
        assert_eq!(dev.exchange(Request::Resume(plan, 1)).unwrap().run_id, 2);
        let second = dev.exchange(Request::Status).unwrap();
        assert_eq!(
            (second.state, second.run_id, second.frames),
            (State::Muted, 2, plan.frames())
        );
        dev.now_us += 5_000_000;
        assert_eq!(dev.exchange(Request::Status).unwrap().state, State::Playing);
        assert_eq!(
            dev.exchange(Request::Session(plan)).unwrap().state,
            State::Rejected
        );
        let fault = dev.exchange(Request::Status).unwrap();
        assert_eq!(
            (fault.state, fault.fault, fault.cleanup),
            (State::Fault, 51, 26)
        );
        assert_eq!(dev.exchange(Request::Status).unwrap(), fault);
    }
}
