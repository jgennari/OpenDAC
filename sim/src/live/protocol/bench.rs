use super::{Session, Transport};
use echolab::bench::wire::{self, Request, State, Status};

impl<T: Transport> Session<T> {
    pub(in crate::live) fn bench(&mut self, request: Request) -> Result<Status, String> {
        if matches!(
            request,
            Request::Run(_) | Request::Session(_) | Request::Resume(_, _)
        ) {
            let expected = self.bench_status.take();
            let status = self.bench_exchange(Request::Status).map_err(|error| {
                format!("Could not confirm EchoLab Live bench status ({error})")
            })?;
            if status.state == State::Playing {
                return Err("EchoLab Live is already running a bench plan".into());
            }
            let powered = matches!(request, Request::Session(_) | Request::Resume(_, _));
            if powered && expected != Some(status) {
                return Err(format!(
                    "EchoLab Live bench state changed before session upload ({status:?})"
                ));
            }
            let ready = match request {
                Request::Resume(_, id) => status.state == State::Muted && id == status.run_id,
                _ => matches!(status.state, State::Idle | State::Complete | State::Timed),
            };
            if !ready || status.fault != 0 || status.cleanup != 0 || status.underruns != 0 {
                return Err(format!("EchoLab Live bench is not ready: {status:?}"));
            }
        }

        self.bench_status = None;
        let status = self
            .bench_exchange(request)
            .map_err(|error| format!("EchoLab Live bench command failed ({error})"))?;
        if request == Request::Status {
            self.bench_status = Some(status);
        }
        Ok(status)
    }

    fn bench_exchange(&mut self, request: Request) -> Result<Status, &'static str> {
        self.exchange_report_with_reads(|seq| wire::encode(seq, request), wire::parse, 1)
    }
}

#[cfg(test)]
mod tests;
