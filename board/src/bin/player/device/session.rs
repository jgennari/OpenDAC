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
            && self
                .preferences
                .poll(&mut t.slot, &t.ui, self.menu.now_us, true)
            && t.slot.session.acquire(SessionMode::Quiescent)
    }
}
