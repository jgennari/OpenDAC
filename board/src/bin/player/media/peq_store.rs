//! Idle foreground adapter for the Internal PEQ store.
//!
//! The caller queues confirmed requests, owns the foreground scheduler and
//! waits for a Control session before invoking this synchronous adapter.

use super::{SessionMode, Slot, internal::Internal};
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
    if !slot.session.owns(SessionMode::Control) {
        return Err(AccessError::Busy);
    }
    let mut device = Internal::open().ok_or(AccessError::Store(Error::Storage))?;
    let mut sector = [0; 512];
    let result = Store::open(&mut device, &mut sector)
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
