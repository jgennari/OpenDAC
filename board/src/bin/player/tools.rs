use opendac::{
    signal::Signal,
    ui::{Event, Framebuffer, Ui},
};

pub(super) struct Tools {
    pub ui: Ui,
    #[cfg(target_os = "none")]
    pub slot: super::media::Slot,
    #[cfg(target_os = "none")]
    pub input_revision: u32,
    pub ready: bool,
    pub pending: Option<Signal>,
    pub active: bool,
    pub start_us: u64,
    idle_deadline_us: Option<u64>,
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
            #[cfg(target_os = "none")]
            input_revision: 0,
            ready: false,
            pending: None,
            active: false,
            start_us: 0,
            idle_deadline_us: None,
            stop: false,
        }
    }
}

impl Tools {
    /// Sample eligibility alongside B-valid, independently of OLED inactivity.
    #[cfg(any(target_os = "none", test))]
    pub fn update_idle_shutdown(&mut self, now: u64, usb: bool) {
        use opendac::ui::{Transport, UsbMode};
        let delay = self.ui.auto_power_off_ms();
        let generating = self.pending.is_some() && !self.ui.live_tool_paused();
        if delay == 0
            || usb
            || self.ui.usb_mode() != UsbMode::Control
            || self.ui.transport() == Some(Transport::Playing)
            || generating
        {
            self.idle_deadline_us = None;
        } else {
            self.idle_deadline_us
                .get_or_insert(now + u64::from(delay) * 1000);
        }
    }

    /// Evaluate after Control HID input so activity on the deadline wins.
    #[cfg(any(target_os = "none", test))]
    pub fn idle_shutdown_due(&self, now: u64) -> bool {
        self.idle_deadline_us.is_some_and(|at| now >= at)
    }

    pub fn input(&mut self, event: Event, now: u64) {
        // Include wake-only clicks, cancelled holds and remote input.
        if event != Event::Rotate(0) {
            self.idle_deadline_us = None;
        }
        let Some(event) = self.ui.wheel_input(event) else {
            return;
        };
        #[cfg(target_os = "none")]
        if event != Event::Rotate(0) {
            self.input_revision = self.input_revision.wrapping_add(1);
        }
        if self.active || self.pending.is_some() {
            #[cfg(target_os = "none")]
            if !self.stop {
                if let Some(signal) = self.ui.live_tool_input(event) {
                    self.pending = Some(signal);
                } else {
                    self.cancel();
                }
            }
            #[cfg(not(target_os = "none"))]
            if matches!(event, Event::Back | Event::Play | Event::Stop) {
                self.cancel();
            }
            return;
        }
        #[cfg(target_os = "none")]
        if self.slot.input(&mut self.ui, event, now) {
            return;
        }
        if let Some(signal) = self.ui.nano_input(event) {
            #[cfg(target_os = "none")]
            self.ui.begin_live_tool();
            if self.ready {
                #[cfg(target_os = "none")]
                self.ui.quiet_music_start();
                // Finish the control input ACK before claiming the codec.
                self.start_us = now + 20_000;
                self.pending = Some(signal);
            } else {
                #[cfg(target_os = "none")]
                self.ui.end_live_tool();
            }
        }
        #[cfg(target_os = "none")]
        if self.ui.music_open() {
            self.slot.opened(&mut self.ui, now);
        }
    }

    #[cfg(target_os = "none")]
    pub fn finish(&mut self, signal: Signal, frames: u32, fault: u8) {
        self.active = false;
        self.pending = None;
        self.stop = false;
        // A rejected module with verified storage retirement never armed
        // audio. Allow another selection. Keep hardware faults latched.
        self.ready &= matches!(fault, 0 | 0xe1..=0xe6 | 0xe8);
        if signal == Signal::BenchTest && frames == signal.frames() && fault == 0 {
            self.ui
                .set_bench_elapsed(opendac::signal::BENCH_DURATION_MS);
        }

        self.ui.end_live_tool();
    }

    #[inline(never)]
    pub fn cancel(&mut self) {
        self.stop = self.active;
        #[cfg(target_os = "none")]
        if self.active {
            return;
        }
        self.pending = None;
        #[cfg(target_os = "none")]
        self.ui.end_live_tool();
    }

    #[cfg(target_os = "none")]
    pub fn native_audio(&mut self, stop: bool, capture: &mut dyn FnMut()) {
        if self.active {
            // Latch faults immediately, including while shutdown is still timed.
            self.ready &=
                self.slot
                    .native_tool_audio(&self.ui, self.pending.unwrap(), stop, capture);
        } else {
            self.slot.native_audio(&self.ui, stop);
        }
    }

    #[cfg(target_os = "none")]
    #[inline(never)]
    pub fn advance_ms(&mut self, elapsed: u32) -> bool {
        let change_due = self.ui.next_change_ms().is_some_and(|ms| ms <= elapsed);
        let step = self.ui.music_scroll_step();
        let nav_step = self.ui.nav_scroll_step();
        self.ui.tick(elapsed);
        self.slot.reading.tick(elapsed)
            || change_due
            || (nav_step != self.ui.nav_scroll_step() && self.slot.nav_scrolls(&self.ui, nav_step))
            || (step != self.ui.music_scroll_step() && self.slot.scrolls(&self.ui, step))
    }

    pub fn render(&mut self, frame: &mut Framebuffer) {
        #[cfg(target_os = "none")]
        self.slot.render(&self.ui, frame, &mut || {});
        #[cfg(not(target_os = "none"))]
        self.ui.render(frame);
        #[cfg(not(target_os = "none"))]
        if let Some(signal) = self.pending {
            frame.playing(signal == Signal::BenchTest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opendac::ui::{Directory, Transport, UsbMode};

    const FIVE_MIN: u64 = 300_000_000;

    #[test]
    fn idle_power_off_restarts_after_input_and_usb_activity() {
        let mut t = Tools::default();
        t.update_idle_shutdown(0, false);
        assert!(!t.idle_shutdown_due(FIVE_MIN - 1));
        assert!(t.idle_shutdown_due(FIVE_MIN));
        t.input(Event::WheelPress, FIVE_MIN);
        assert!(!t.idle_shutdown_due(FIVE_MIN));
        t.input(Event::WheelRelease, FIVE_MIN + 1);
        for mode in [UsbMode::Control, UsbMode::Dac, UsbMode::File] {
            t.ui.set_usb_mode(mode);
            t.update_idle_shutdown(FIVE_MIN + 1, mode == UsbMode::Control);
            assert!(!t.idle_shutdown_due(3 * FIVE_MIN));
        }
        t.ui.set_usb_mode(UsbMode::Control);
        t.update_idle_shutdown(3 * FIVE_MIN, false);
        assert!(!t.idle_shutdown_due(4 * FIVE_MIN - 1));
        assert!(t.idle_shutdown_due(4 * FIVE_MIN));
    }

    #[test]
    fn playing_and_generating_suspend_timer_but_pause_restarts_it() {
        let mut t = Tools {
            ui: Ui::default(),
            ..Default::default()
        };
        t.ui.open_music(Directory::Loaded {
            folders: 0,
            tracks: 1,
        });
        t.input(Event::Play, 0);
        assert_eq!(t.ui.transport(), Some(Transport::Playing));
        t.update_idle_shutdown(0, false);
        assert!(!t.idle_shutdown_due(FIVE_MIN));
        t.input(Event::Play, FIVE_MIN);
        assert_eq!(t.ui.transport(), Some(Transport::Paused));
        t.update_idle_shutdown(FIVE_MIN, false);
        assert!(t.idle_shutdown_due(2 * FIVE_MIN));

        let mut t = Tools {
            pending: Some(Signal::Sine(440)),
            ..Default::default()
        };
        t.ui.begin_live_tool();
        t.update_idle_shutdown(0, false);
        assert!(!t.idle_shutdown_due(FIVE_MIN));
        t.ui.live_tool_input(Event::Play);
        t.update_idle_shutdown(FIVE_MIN, false);
        assert!(t.idle_shutdown_due(2 * FIVE_MIN));
    }

    #[test]
    fn off_disables_auto_power_off() {
        let mut t = Tools::default();
        for e in [
            Event::Rotate(2),
            Event::Select,
            Event::Rotate(1),
            Event::Select,
            Event::Rotate(-3),
            Event::Select,
        ] {
            t.input(e, 0);
        }
        assert_eq!(t.ui.auto_power_off_ms(), 0);
        t.update_idle_shutdown(0, false);
        assert!(!t.idle_shutdown_due(u64::MAX));
    }
}
