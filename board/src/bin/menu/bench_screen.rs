#[cfg(target_os = "none")]
use echolab::bench::wire;
use echolab::bench::{
    device::Bench,
    local::Controller,
    wire::{Request, Status},
};
#[cfg(target_os = "none")]
use echolab::live::Report;
use echolab::ui::{Event, Framebuffer, Ui};

pub(super) struct BenchScreen {
    ui: Ui,
    editing: bool,
    preview_from_menu: bool,
    controller: Controller,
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
            ui: Ui::nano(),
            editing: false,
            preview_from_menu: false,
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

    pub fn render(&self, frame: &mut Framebuffer) {
        if self.editing {
            self.controller.render(frame);
        } else {
            self.ui.render(frame);
        }
    }

    #[cfg(target_os = "none")]
    pub fn advance_ms(&mut self, elapsed: u32) -> bool {
        if self.editing {
            return self.controller.advance_ms(elapsed);
        }
        let asleep = self.ui.asleep();
        self.ui.tick(elapsed);
        asleep != self.ui.asleep()
    }

    pub fn input(&mut self, event: Event, now: u64) {
        if !self.editing {
            if let Some(signal) = self.ui.nano_input(event) {
                self.preview_from_menu = signal == echolab::signal::Signal::BenchTest;
                self.editing = self.controller.select_signal(signal);
            }
            return;
        }
        if self.preview_from_menu && !matches!(event, Event::Play | Event::Select | Event::Back) {
            return;
        }
        // A single Back can stop or disarm, but never hide a pending run.
        if event == Event::Back
            && !self.controller.active()
            && !self.controller.armed()
            && (self.preview_from_menu
                || self.controller.field() != echolab::bench::local::Field::Test)
        {
            self.controller.input(Event::Back);
            self.editing = false;
            return;
        }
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
        let scope = self.allowed
            && self.editing
            && !self.preview_from_menu
            && self.controller.field() != echolab::bench::local::Field::Test;
        let status = self.backend.request(request, scope);
        if run_id != status.run_id {
            // Give EP0 time to acknowledge a newly queued plan.
            self.start_at_us = now + 20_000;
        }
        self.sync_status();
        status
    }
}
