//! Serialized on the foreground loop, outside audio and USB storage sessions.
use super::{Slot, Ui, internal::Internal, storage::Source};
use opendac_board::preferences::{load_with_scratch, save_with_scratch};

#[derive(Default)]
pub(crate) struct Preferences {
    enabled: bool,
    saved: [u8; 8],
    observed: [u8; 8],
    due: u64,
    pub(crate) save_counts: [u32; 2],
}

impl Preferences {
    #[inline(never)]
    pub(crate) fn boot(&mut self, slot: &mut Slot, ui: &mut Ui) {
        if !opendac_board::emmc::Emmc::present(&mut super::Bus::new()) {
            return;
        }
        ui.enable_internal_storage();
        if let Some(mut device) = Internal::open() {
            let record = load_with_scratch(&mut device, slot.storage_scratch.sector());
            if !device.release() {
                slot.session.release(false);
                return;
            }
            if let Some(bytes) = record {
                ui.restore_settings(bytes);
            }
        }
        // Restoring Safe or Fixed can change the effective level. Don't write
        // that change back just because the player was turned on.
        self.saved = ui.settings_bytes();
        self.observed = self.saved;
        self.enabled = true;
    }

    #[inline(never)]
    pub(crate) fn poll(&mut self, slot: &mut Slot, ui: &Ui, now: u64, flush: bool) -> bool {
        if !self.enabled || slot.session.blocked() {
            return !slot.session.blocked();
        }
        let bytes = ui.settings_bytes();
        if bytes != self.observed {
            self.observed = bytes;
            self.due = now + 2_000_000;
        }
        if bytes == self.saved || (!flush && now < self.due) {
            return true;
        }
        // A full or unavailable volume must not stall each foreground poll.
        self.due = now + 60_000_000;
        if !slot.peq_quiesce() {
            return false;
        }
        let written = if let Some(volume) = slot.media.as_mut().and_then(|m| m.volume.as_mut())
            && volume.device().internal()
        {
            volume.invalidate_cache();
            match volume.device().card.borrow_mut().as_mut() {
                Some(Source::Internal(device)) => {
                    save_with_scratch(device, bytes, slot.storage_scratch.sector())
                }
                _ => false,
            }
        } else if let Some(mut device) = Internal::open() {
            let written = save_with_scratch(&mut device, bytes, slot.storage_scratch.sector());
            if !device.release() {
                slot.session.release(false);
                return false;
            }
            written
        } else {
            false
        };
        if written {
            self.saved = bytes;
            let count = &mut self.save_counts[usize::from(flush)];
            *count = count.saturating_add(1);
        }
        true
    }
}
