use super::*;
use opendac::device_protocol::power::{self, Command, Stage};
use opendac_board::power::{Power, State, Step};

pub(super) struct Shutdown {
    policy: Power,
    blocked: bool,
}

impl Default for Shutdown {
    fn default() -> Self {
        Self {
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
                    }
                }
                _ => {}
            }
        }
        #[cfg(virtual_nano_irq)]
        opendac_board::decode_core::virtual_wait(500);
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
