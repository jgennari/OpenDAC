use opendac::{
    signal::Signal,
    ui::{Event, Framebuffer, Ui},
};

pub(super) struct Tools {
    pub ui: Ui,
    #[cfg(target_os = "none")]
    pub slot: super::media::Slot,
    pub ready: bool,
    pub pending: Option<Signal>,
    pub active: bool,
    pub start_us: u64,
    pub stop: bool,
}

impl Default for Tools {
    fn default() -> Self {
        let mut ui = Ui::nano();
        ui.enable_music();
        Self {
            ui,
            #[cfg(target_os = "none")]
            slot: Default::default(),
            ready: false,
            pending: None,
            active: false,
            start_us: 0,
            stop: false,
        }
    }
}

impl Tools {
    pub fn input(&mut self, event: Event, now: u64) {
        if self.active || self.pending.is_some() {
            if matches!(event, Event::Back | Event::Play) {
                self.cancel();
            }
            return;
        }
        #[cfg(target_os = "none")]
        if self.slot.input(&mut self.ui, event, now) {
            return;
        }
        if let Some(signal) = self.ui.nano_input(event)
            && self.ready
        {
            // Finish the USB control input ACK before blocking on codec startup.
            self.start_us = now + 20_000;
            self.pending = Some(signal);
        }
        #[cfg(target_os = "none")]
        if self.ui.music_open() {
            self.slot.opened(now);
        }
    }

    #[cfg(target_os = "none")]
    pub fn finish(&mut self, signal: Signal, frames: u32, fault: u8) {
        self.active = false;
        self.ready &= fault == 0;
        if signal == Signal::BenchTest && frames == signal.frames() && fault == 0 {
            self.ui
                .set_bench_elapsed(opendac::signal::BENCH_DURATION_MS);
        }
    }

    pub fn cancel(&mut self) {
        self.pending = None;
        self.stop = self.active;
    }

    #[cfg(target_os = "none")]
    #[inline(never)]
    pub fn advance_ms(&mut self, elapsed: u32) -> bool {
        let change_due = self.ui.next_change_ms().is_some_and(|ms| ms <= elapsed);
        let step = self.ui.music_scroll_step();
        self.ui.tick(elapsed);
        change_due || (step != self.ui.music_scroll_step() && self.slot.scrolls(&self.ui))
    }

    pub fn render(&self, frame: &mut Framebuffer) {
        #[cfg(target_os = "none")]
        self.slot.render(&self.ui, frame, &mut || {});
        #[cfg(not(target_os = "none"))]
        self.ui.render(frame);
        if let Some(signal) = self.pending {
            frame.playing(signal == Signal::BenchTest);
        }
    }
}
