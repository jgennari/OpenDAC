//! Checked Internal PEQ access in idle and SD playback sessions.

use super::{SessionMode, Slot, internal::Internal, storage::Source};
use opendac::peq::{Profile, builtin};
use opendac_board::preferences::peq::{Error, Selected, Selection, Store};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AccessError {
    Busy,
    Retire,
    Store(Error),
}

#[inline(never)]
pub(crate) fn with_store<R>(
    slot: &mut Slot,
    operation: impl FnOnce(&mut Store<'_, Internal>) -> Result<R, Error>,
) -> Result<R, AccessError> {
    if slot.native_busy() || !slot.audio_released() {
        return Err(AccessError::Busy);
    }
    if !slot.peq_quiesce() {
        return Err(AccessError::Retire);
    }
    if slot.session.owns(SessionMode::Music)
        && let Some(volume) = slot.media.as_mut().and_then(|media| media.volume.as_mut())
        && volume.device().internal()
    {
        volume.invalidate_cache();
        let mut card = volume.device().card.borrow_mut();
        let Some(Source::Internal(device)) = card.as_mut() else {
            return Err(AccessError::Busy);
        };
        return Store::open(device, &mut slot.storage_scratch)
            .and_then(|mut store| operation(&mut store))
            .map_err(AccessError::Store);
    }
    if !(slot.session.owns(SessionMode::Control) || slot.session.owns(SessionMode::Music)) {
        return Err(AccessError::Busy);
    }
    let mut device = Internal::open().ok_or(AccessError::Store(Error::Storage))?;
    let result = Store::open(&mut device, &mut slot.storage_scratch)
        .and_then(|mut store| operation(&mut store))
        .map_err(AccessError::Store);
    if !device.release() {
        slot.session.release(false);
        return Err(AccessError::Retire);
    }
    result
}

/// Restore locally owned profiles. An imported selection retains its full
/// source reference and needs fresh validation by the discovery coordinator.
pub(crate) fn restore(
    store: &mut Store<'_, Internal>,
) -> (Selection, Result<Option<Profile>, Error>) {
    let selection = store.selection();
    let profile = match selection.source {
        Selected::BuiltIn(index) => Ok(Some(builtin(index.into()))),
        Selected::User(id) => store.preset(id).map(|preset| Some(preset.profile)),
        Selected::None | Selected::Imported(_) => Ok(None),
    };
    (selection, profile)
}

pub(super) struct PlaybackStore<'a, 'b> {
    internal: &'a mut Internal<super::storage::PlaybackBus<'b>>,
    admit: &'a core::cell::Cell<bool>,
    verify: Option<u32>,
}

impl opendac_board::preferences::Storage for PlaybackStore<'_, '_> {
    fn read_sector(&mut self, lba: u32, sector: &mut [u8; 512]) -> bool {
        let verify = self.verify.take() == Some(lba);
        (verify || self.admit.get()) && self.internal.read_sector(lba, sector)
    }

    fn write_sector(&mut self, lba: u32, sector: &[u8; 512]) -> bool {
        let written = self.admit.get() && self.internal.write_sector(lba, sector);
        self.verify = written.then_some(lba);
        written
    }
}

#[inline(never)]
pub(super) fn with_playback_store<R>(
    slot: &mut Slot,
    ui: &opendac::ui::Ui,
    operation: impl FnOnce(&mut Store<'_, PlaybackStore<'_, '_>>) -> Result<R, Error>,
) -> Result<R, AccessError> {
    with_sd_transaction(slot, ui, |internal, admit, scratch| {
        let mut io = PlaybackStore {
            internal,
            admit,
            verify: None,
        };
        Store::open(&mut io, scratch).and_then(|mut store| operation(&mut store))
    })
}

#[inline(never)]
pub(super) fn with_sd_transaction<R>(
    slot: &mut Slot,
    ui: &opendac::ui::Ui,
    operation: impl FnOnce(
        &mut Internal<super::storage::PlaybackBus<'_>>,
        &core::cell::Cell<bool>,
        &mut opendac_board::preferences::peq::Scratch,
    ) -> Result<R, Error>,
) -> Result<R, AccessError> {
    use super::storage::{PlaybackBus, ticks};
    use opendac::ui::Transport;

    if !slot.session.owns(SessionMode::Music) || slot.native_fault != 0 {
        return Err(AccessError::Busy);
    }
    let Some(media) = slot
        .media
        .as_mut()
        .filter(|media| media.peq_write_admitted(ui))
    else {
        return Err(AccessError::Busy);
    };
    let paused = ui.transport() == Some(Transport::Paused);
    let volume = ui.music_volume();
    let start = ticks();
    let admit = core::cell::Cell::new(true);
    let mut pump = || {
        let ready = media.peq_write_pump(paused, volume);
        // Latch once the issue window expires, even if the timer wraps
        // during an eMMC operation. Continue pumping until retirement.
        admit.set(admit.get() && ready && start.wrapping_sub(ticks()) & 0xffffff < 150_000 * 48);
    };

    let (result, retired) = match Internal::open_independent(PlaybackBus::new(&mut pump)) {
        Ok(mut internal) => {
            let result = operation(&mut internal, &admit, &mut slot.storage_scratch)
                .map_err(AccessError::Store);
            (result, internal.release())
        }
        Err(retired) => (Err(AccessError::Store(Error::Storage)), retired),
    };
    if !retired {
        slot.native_fault = 0xf2;
        slot.session.release(false);
        return Err(AccessError::Retire);
    }
    result
}
