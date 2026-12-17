#[cfg(target_os = "none")]
use echolab::bench::wire;
use echolab::bench::{
    device::Bench,
    local::Controller,
    wire::{Request, Status},
};
#[cfg(target_os = "none")]
use echolab::live::Report;
use echolab::ui::Event;

pub(super) struct BenchScreen {
    pub controller: Controller,
    pub backend: Bench,
    pub start_at_us: u64,
    allowed: bool,
}

impl Default for BenchScreen {
    fn default() -> Self {
        Self::new(false)
    }
}

impl BenchScreen {
    pub fn new(ready: bool) -> Self {
        Self {
            controller: Controller::new(),
            backend: Bench::new(ready),
            start_at_us: 0,
            allowed: false,
        }
    }
    pub fn authorize(&mut self, allowed: bool) -> bool {
        if self.allowed == allowed {
            return false;
        }
        self.allowed = allowed;
        if let Some(request) = self.controller.set_scope_authority(allowed) {
            self.backend.request(request, allowed);
        }
        self.sync_status();
        true
    }

    pub fn sync_status(&mut self) {
        self.controller.update_status(self.backend.status);
    }

    pub fn input(&mut self, event: Event, now: u64) {
        if let Some(request) = self.controller.input(event) {
            self.request(request, now);
        }
    }

    #[cfg(target_os = "none")]
    pub fn reply(&mut self, report: &Report, now: u64, dirty: &mut bool) -> Option<Report> {
        let (seq, request) = wire::decode(report)?;
        if request == Request::Stop && self.controller.armed() {
            self.controller.input(Event::Back);
            *dirty = true;
        }
        let previous = self.backend.status;
        let status = self.request(request, now);
        if previous.run_id != status.run_id
            && let Some(plan) = &self.backend.pending
        {
            self.controller.observe_plan(plan);
        }
        *dirty |= previous != self.backend.status;
        Some(wire::reply(seq, status))
    }

    fn request(&mut self, request: Request, now: u64) -> Status {
        let run_id = self.backend.status.run_id;
        let status = self.backend.request(request, self.allowed);
        if run_id != status.run_id {
            // Give EP0 time to acknowledge a newly queued plan.
            self.start_at_us = now + 20_000;
        }
        self.sync_status();
        status
    }
}
