use super::*;
use crate::session::SessionMode;

impl DeviceMenu {
    /// Foreground request after an active session has unwound. A failed
    /// release retains its owner and bars all later arena users.
    #[inline(never)]
    pub(super) fn request_quiescence(&mut self) -> bool {
        let t = &mut self.menu.tools;
        if t.slot.session.owns(SessionMode::Quiescent) {
            return true;
        }
        if !t.slot.audio_released() {
            t.slot.session.release(false);
            return false;
        }
        t.cancel();
        t.slot.close(&mut t.ui, opendac::ui::Directory::Missing)
            && t.slot.session.acquire(SessionMode::Quiescent)
    }
}
