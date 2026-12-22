//! Foreground ownership of SYSRAM0 and the peripherals that can access it.

#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum SessionMode {
    #[default]
    Control = 1,
    Music = 2,
    UsbDac = 3,
    UsbFile = 4,
    LiveTools = 5,
    SdRemount = 6,
    Quiescent = 7,
}

#[derive(Default)]
pub(super) struct Session {
    mode: SessionMode,
    blocked: bool,
}

impl Session {
    pub(super) fn owns(&self, mode: SessionMode) -> bool {
        !self.blocked && self.mode == mode
    }

    pub(super) fn blocked(&self) -> bool {
        self.blocked
    }

    fn set(&mut self, mode: SessionMode) {
        self.mode = mode;
        self.publish();
    }

    pub(super) fn publish(&self) {
        #[cfg(target_os = "none")]
        super::crash::set_session_mode(self.mode);
    }

    pub(super) fn acquire(&mut self, mode: SessionMode) -> bool {
        if !self.owns(SessionMode::Control) {
            return false;
        }
        self.set(mode);
        true
    }

    pub(super) fn mounted(&mut self) {
        debug_assert!(self.owns(SessionMode::SdRemount));
        self.set(SessionMode::Music);
    }

    #[cfg(target_os = "none")]
    pub(super) fn wake_from_standby(&mut self) {
        debug_assert!(self.owns(SessionMode::Quiescent));
        self.set(SessionMode::Control);
    }

    pub(super) fn release(&mut self, verified: bool) {
        if !verified {
            self.blocked = true;
        }
        if !self.blocked && self.mode != SessionMode::Quiescent {
            self.set(SessionMode::Control);
        }
    }
}
