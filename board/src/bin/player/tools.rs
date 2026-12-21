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
            #[cfg(all(target_os = "none", feature = "audio-engine-output-irq"))]
            if !self.stop {
                if let Some(signal) = self.ui.live_tool_input(event) {
                    self.pending = Some(signal);
                } else {
                    self.cancel();
                }
            }
            #[cfg(not(all(target_os = "none", feature = "audio-engine-output-irq")))]
            if matches!(event, Event::Back | Event::Play) {
                self.cancel();
            }
            return;
        }
        #[cfg(target_os = "none")]
        if self.slot.input(&mut self.ui, event, now) {
            return;
        }
        if let Some(signal) = self.ui.nano_input(event) {
            #[cfg(all(target_os = "none", feature = "audio-engine-output-irq"))]
            self.ui.begin_live_tool();
            if self.ready {
                #[cfg(all(target_os = "none", feature = "audio-engine-output-irq"))]
                self.ui.quiet_music_start();
                // Finish the control input ACK before claiming the codec.
                self.start_us = now + 20_000;
                self.pending = Some(signal);
            } else {
                #[cfg(all(target_os = "none", feature = "audio-engine-output-irq"))]
                self.ui.end_live_tool();
            }
        }
        #[cfg(target_os = "none")]
        if self.ui.music_open() {
            self.slot.opened(now);
        }
    }

    #[cfg(target_os = "none")]
    pub fn finish(&mut self, signal: Signal, frames: u32, fault: u8) {
        self.active = false;
        self.pending = None;
        self.stop = false;
        self.ready &= fault == 0;
        if signal == Signal::BenchTest && frames == signal.frames() && fault == 0 {
            self.ui
                .set_bench_elapsed(opendac::signal::BENCH_DURATION_MS);
        }
        #[cfg(feature = "audio-engine-output-irq")]
        self.ui.end_live_tool();
    }

    pub fn cancel(&mut self) {
        self.stop = self.active;
        #[cfg(all(target_os = "none", feature = "audio-engine-output-irq"))]
        if self.active {
            return;
        }
        self.pending = None;
        #[cfg(all(target_os = "none", feature = "audio-engine-output-irq"))]
        self.ui.end_live_tool();
    }

    #[cfg(all(target_os = "none", feature = "audio-engine-output-irq"))]
    pub fn native_audio(&mut self, stop: bool) {
        if self.active {
            self.slot
                .native_tool_audio(&self.ui, self.pending.unwrap(), stop);
        } else {
            self.slot.native_audio(&self.ui, stop);
        }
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
        #[cfg(not(all(target_os = "none", feature = "audio-engine-output-irq")))]
        if let Some(signal) = self.pending {
            frame.playing(signal == Signal::BenchTest);
        }
    }
}
