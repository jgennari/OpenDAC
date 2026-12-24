use super::*;
use opendac::device_protocol::power::{self, Command, Stage};
use opendac_board::power::{Power, State, Step};

#[path = "cutoff.rs"]
mod cutoff;
use cutoff::Cutoff;

struct PowerBus;

impl cutoff::Bus for PowerBus {
    #[expect(unsafe_code)]
    fn read(&self, address: u32) -> u32 {
        // SAFETY: private adapter used only by cutoff with aligned MMIO constants.
        unsafe { (address as *const u32).read_volatile() }
    }

    #[expect(unsafe_code)]
    fn write(&mut self, address: u32, value: u32) {
        // SAFETY: only after audio, storage and panel owners have retired.
        unsafe { (address as *mut u32).write_volatile(value) }
    }
}

pub(super) struct Shutdown {
    cutoff: Cutoff,
    policy: Power,
    blocked: bool,
    wheel_standby: bool,
}

impl Default for Shutdown {
    fn default() -> Self {
        Self {
            cutoff: Cutoff::Disabled,
            policy: Power::new(0, 0, 0),
            blocked: false,
            wheel_standby: false,
        }
    }
}

impl Shutdown {
    pub(super) fn requested(&self) -> bool {
        self.policy.state() != State::Running
    }

    fn stage(&self) -> Stage {
        match self.policy.state() {
            State::Running => Stage::Running,
            State::Stopping(_, Step::SilenceAudio) => Stage::SilenceAudio,
            State::Stopping(_, Step::FinishStorage) => Stage::FinishStorage,
            State::Stopping(_, Step::BlankDisplay) => Stage::BlankDisplay,
            State::Quiesced(_) => Stage::Quiesced,
        }
    }

    pub(super) fn reply(
        &mut self,
        request: &device_protocol::Report,
    ) -> Option<device_protocol::Report> {
        if power::command(request)? == Command::Shutdown {
            self.wheel_standby = false;
            self.policy.request_shutdown();
        }
        Some(power::response(request, self.stage(), self.blocked))
    }
}

impl DeviceMenu {
    pub(super) fn power_stopping(&self) -> bool {
        self.shutdown.requested()
    }

    pub(super) fn request_pending_power(&mut self) {
        if !self.power_stopping()
            && self.loader_at_us.is_none()
            && self.usb.is_control()
            && self.menu.tools.ui.usb_mode() == UsbMode::Control
            && let Some(action) = self.menu.power_due.take()
        {
            if action == Action::Shutdown {
                self.shutdown.cutoff = Cutoff::Pending;
            }
            self.shutdown.wheel_standby = action == Action::Standby;
            self.shutdown.policy.request_shutdown();
            self.menu.tools.cancel();
            self.menu.tools.stop = true;
        }
    }

    pub(super) fn poll_power(&mut self) -> bool {
        if !self.power_stopping() {
            return false;
        }
        self.menu.advance_clock();
        if !self.shutdown.blocked {
            match self.shutdown.policy.state() {
                State::Stopping(_, Step::SilenceAudio) => {
                    // Active playback has unwound. Check its readback before
                    // allowing the owner to surrender storage and other resources.
                    self.shutdown.blocked =
                        !self.menu.tools.slot.audio_released() || !native::audio_idle();
                    if !self.shutdown.blocked {
                        self.shutdown.policy.complete(Step::SilenceAudio);
                    }
                }
                State::Stopping(_, Step::FinishStorage) => {
                    self.shutdown.blocked = !self.request_quiescence();
                    if !self.shutdown.blocked {
                        self.shutdown.policy.complete(Step::FinishStorage);
                    }
                }
                State::Stopping(_, Step::BlankDisplay) => {
                    self.shutdown.blocked = !self.blank_panel();
                    if !self.shutdown.blocked {
                        self.shutdown.policy.complete(Step::BlankDisplay);
                        if self.shutdown.wheel_standby {
                            self.menu.power = StartupKey::default();
                            self.menu.controls = Controls::two_edges_per_detent();
                        }
                    }
                }
                State::Quiesced(_) if self.shutdown.wheel_standby => self.poll_wheel_wake(),
                State::Quiesced(_) => {
                    self.shutdown.blocked =
                        !self.shutdown.cutoff.poll(&mut PowerBus, self.menu.now_us);
                }
                State::Running => {}
            }
        }
        true
    }

    #[inline(never)]
    fn poll_wheel_wake(&mut self) {
        let now = self.menu.now_us;
        let wheel = self.menu.power.down(now, Menu::pins() & WHEEL_PIN != 0);
        let mut click = false;
        self.menu.controls.sample(
            now,
            Inputs {
                wheel,
                ..Inputs::default()
            },
            |event| {
                click |= event == Event::WheelClick;
            },
        );
        if !click {
            return;
        }

        // Refresh the panel and consume the wake gesture before resuming service.
        self.menu.tools.ui.wheel_input(Event::WheelPress);
        self.menu.tools.ui.wheel_input(Event::WheelRelease);
        self.menu.panel_asleep = false;
        self.panel_bank = false;
        self.menu.render(&mut self.frame);
        update_panel(self, true);
        if !self.shutdown.wheel_standby {
            // A Control Shutdown command can arrive while the panel is waking.
            self.shutdown.blocked = !self.blank_panel();
        } else if self.oled_healthy {
            let t = &mut self.menu.tools;
            t.slot.session.wake_from_standby();
            if t.ui.music_open() {
                t.slot.opened(&mut t.ui, self.menu.now_us);
            }
            t.stop = false;
            self.menu.controls = Controls::two_edges_per_detent();
            self.menu.play = StartupKey::default();
            self.menu.dirty = true;
            self.revision = self.revision.wrapping_add(1);
            self.shutdown = Shutdown::default();
        } else {
            self.frame = Framebuffer::default();
            self.shutdown.blocked = true;
        }
    }

    #[inline(never)]
    fn blank_panel(&mut self) -> bool {
        if !opendac_board::panel_bus::standby_with(self) {
            return false;
        }
        self.frame = Framebuffer::default();
        self.revision = self.revision.wrapping_add(1);
        true
    }
}
