use super::*;
use opendac::device_protocol::power::{self, Command, Stage};
use opendac_board::power::{Power, State, Step};

#[path = "cutoff.rs"]
mod cutoff;
use cutoff::{Cutoff, UsbRestart};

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
    restart: UsbRestart,
    policy: Power,
    blocked: bool,
}

impl Default for Shutdown {
    fn default() -> Self {
        Self {
            cutoff: Cutoff::Disabled,
            restart: UsbRestart::default(),
            policy: Power::new(0, 0, 0),
            blocked: false,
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
            && (self.menu.power_due
                || (self.menu.tools.idle_shutdown_due(self.menu.now_us) && !Menu::usb_present()))
        {
            self.shutdown.cutoff = Cutoff::Pending;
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
                    let t = &mut self.menu.tools;
                    self.shutdown.blocked = !t.slot.peq_finish_storage(&mut t.ui, self.menu.now_us)
                        || !self.request_quiescence();
                    if !self.shutdown.blocked {
                        self.shutdown.policy.complete(Step::FinishStorage);
                    }
                }
                State::Stopping(_, Step::BlankDisplay) => {
                    self.shutdown.blocked = !self.blank_panel();
                    if !self.shutdown.blocked {
                        self.shutdown.policy.complete(Step::BlankDisplay);
                    }
                }
                State::Quiesced(_) => {
                    let now = self.menu.now_us;
                    if !self.shutdown.cutoff.poll(&mut PowerBus, now) {
                        self.shutdown.blocked = true;
                    } else if !matches!(self.shutdown.cutoff, Cutoff::Released)
                        && self.shutdown.restart.poll(&PowerBus, now)
                    {
                        reset_to_rom(false);
                    }
                }
                State::Running => {}
            }
        }
        true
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
