//! Foreground PEQ library. Call Slot::peq_boot after the RAM proof and before
//! the first engine service. Forward each acknowledged control Preference to
//! Slot::peq_preference. Call Slot::peq_service from the idle device loop and
//! from device/playback.rs between native service iterations. Pass the actual
//! output rate (zero at idle). OR the result into the panel dirty flag.
//!
//! Media's native service owns the only playing-volume discovery poll and
//! arbitration with the decoder. The device loop must call peq_quiesce before
//! any exclusive storage or clock handoff that bypasses Slot::close. Request
//! peq_rescan after USB File ownership returns, before publishing old rows.

use super::{
    Bus, Disk, DiskError, NativeCard, SessionMode, Slot, Volume, inserted, internal::Internal,
    storage,
};
use core::{
    cell::{Cell, RefCell},
    fmt::{self, Write},
};
use opendac::{
    peq::{
        NAMES, Profile, builtin,
        import::{Import, Reason},
    },
    ui::{
        Ui,
        peq::{
            Equalizer, Id, Policy, Preset, Row, Rows, Source, StorageOp, StorageRequest,
            StorageResult,
        },
    },
};
use opendac_board::{
    fat::{
        self,
        peq::{
            self, Discovery, Failure, Location, Mount, Original, Rejection, Source as Medium, Step,
        },
    },
    library::CatalogStorage,
    preferences::peq::{self as store, Error, Selected, Selection, Store},
    sd::{self, Controller, OwnedCard, StreamingError},
};

#[path = "equalizer/rows.rs"]
mod rows;
use rows::{ImportRow, PAGE, Window, flag, viewport};

const BOTH: u8 = 3;
const RATE: u32 = 48_000;

#[derive(Clone, Copy)]
struct Choice {
    reference: store::Original,
    original: Option<Original>,
    row: Row,
}

#[derive(Clone, Copy)]
struct Restore {
    choice: Choice,
    selection: Selection,
    preamp: Option<i16>,
}

#[derive(Clone, Copy)]
enum Job {
    Scan,
    Find(store::Original),
    Read(Choice),
}

enum Mutation {
    Saved(store::Preset, Selection),
    Renamed(store::Preset),
    Deleted(u32, Selection),
}

pub(super) struct Library {
    aux_card: &'static NativeCard,
    aux_volume: core::ptr::NonNull<Option<Volume>>,
    worker: Discovery,
    bytes: [u8; peq::MAX_BYTES],
    aux_source: Option<Medium>,
    parked_internal: bool,
    generation: u32,
    pending: bool,
    restart_pending: bool,
    job: Option<Job>,
    scans: u8,
    window: Window,
    building: Window,
    after: Option<ImportRow>,
    users: [Option<store::Preset>; store::CAPACITY],
    request: Option<StorageRequest>,
    request_at: u64,
    boot: Option<Restore>,
    read: Option<Choice>,
    last_import: Option<Choice>,
    selected_import: Option<store::Original>,
    confirmed: Selection,
    preference: Option<(Selection, i16)>,
    preference_error: bool,
    reload_users: bool,
    retry_at: u64,
    media_inserted: bool,
}

const ARENA_OFFSET: usize = CatalogStorage::WORK_BYTES;
const AUX_OFFSET: usize =
    ARENA_OFFSET + size_of::<Library>().next_multiple_of(align_of::<NativeCard>());
const AUX_VOLUME_OFFSET: usize =
    (AUX_OFFSET + size_of::<NativeCard>()).next_multiple_of(align_of::<Volume>());
const _: () = {
    assert!(AUX_VOLUME_OFFSET + size_of::<Option<Volume>>() <= CatalogStorage::WORDS * 4);

    assert!(ARENA_OFFSET.is_multiple_of(align_of::<Library>()));
    assert!(align_of::<Library>() <= 32 && align_of::<NativeCard>() <= 32);
    assert!(align_of::<Option<Volume>>() == align_of::<Volume>() && align_of::<Volume>() <= 32);
};

impl Library {
    // A distinct subrange from Folders::mount. Initialize each large field
    // directly after proof, with a single owner for the player's lifetime.
    #[inline(never)]
    #[expect(unsafe_code)]
    unsafe fn attach(base: *mut u8) -> &'static mut Self {
        unsafe {
            let card = base.add(AUX_OFFSET).cast::<NativeCard>();
            let volume = base.add(AUX_VOLUME_OFFSET).cast::<Option<Volume>>();
            card.write(RefCell::new(None));
            volume.write(None);
            let p = base.add(ARENA_OFFSET).cast::<Self>();
            macro_rules! init {
                ($($field:ident: $value:expr),+ $(,)?) => {
                    let _ = |Self { bytes: _, $($field: _,)+ }| {};
                    $((&raw mut (*p).$field).write($value);)+
                };
            }
            (&raw mut (*p).bytes).write_bytes(0, 1);
            init!(
                aux_card: &*card, aux_volume: core::ptr::NonNull::new_unchecked(volume),
                worker: Discovery::new(),
                aux_source: None, parked_internal: false,
                generation: 1, pending: false, restart_pending: false, job: None, scans: BOTH,
                window: Window::EMPTY, building: Window::EMPTY, after: None,
                users: [None; store::CAPACITY],
                request: None, request_at: 0, boot: None, read: None, last_import: None,
                selected_import: None, confirmed: Selection::default(),
                preference: None, preference_error: false, reload_users: false, retry_at: 0,
                media_inserted: inserted(),
            );
            &mut *p
        }
    }

    pub(super) fn auxiliary_open(&self) -> bool {
        self.aux_source.is_some()
    }

    fn restart(&mut self) {
        self.building = Window::EMPTY;
        self.after = None;
        self.scans = BOTH;
        if matches!(self.job, Some(Job::Scan)) {
            if self.pending {
                self.restart_pending = true;
            } else {
                self.cancel();
            }
        }
    }

    fn cancel(&mut self) {
        self.worker.cancel();
        self.job = None;
        self.pending = false;
        self.restart_pending = false;
    }

    fn mount_changed(&mut self) {
        self.cancel();
        self.generation = self.generation.wrapping_add(1);
        self.restart();
    }

    fn wanted(&self) -> Option<Medium> {
        self.worker
            .job_mount()
            .map(|mount| mount.source)
            .or_else(|| {
                self.read
                    .or_else(|| self.boot.map(|boot| boot.choice))
                    .and_then(|choice| medium(choice.reference.medium))
            })
            .or_else(|| {
                [Medium::Internal, Medium::Sd]
                    .into_iter()
                    .find(|&src| self.scans & flag(src) != 0)
            })
    }

    fn refresh_users<D: opendac_board::preferences::Storage>(&mut self, store: &mut Store<'_, D>) {
        for (i, user) in self.users.iter_mut().enumerate() {
            *user = store.preset_at(i).ok().flatten();
        }
    }

    fn cache_user(&mut self, saved: store::Preset) {
        let slot = self
            .users
            .iter()
            .position(|slot| slot.is_some_and(|p| p.id == saved.id))
            .or_else(|| self.users.iter().position(Option::is_none));
        if let Some(slot) = slot {
            self.users[slot] = Some(saved);
        }
    }

    // Keep list rendering's scratch out of the storage and discovery calls.
    #[inline(never)]
    fn list(&mut self, eq: &mut Equalizer) -> bool {
        let Some(request) = eq.list_request() else {
            return false;
        };
        match request.source {
            Source::BuiltIn => false,
            Source::User => {
                let mut users = self.users.each_ref().map(Option::as_ref);
                users.sort_unstable_by(|a, b| match (a, b) {
                    (Some(a), Some(b)) => a
                        .name
                        .iter()
                        .map(u8::to_ascii_lowercase)
                        .cmp(b.name.iter().map(u8::to_ascii_lowercase)),
                    _ => b.is_some().cmp(&a.is_some()),
                });
                let count = users.iter().flatten().count();
                eq.set_rows(
                    request,
                    viewport(request, 1, count as u16, 0, false, count, |i| {
                        let user = users.get(i)?.as_ref()?;
                        Some(user_row(user))
                    }),
                )
            }
            Source::Imported => {
                let window = if self.window.count == 0 && self.after.is_none() && self.scans != 0 {
                    &self.building
                } else {
                    &self.window
                };
                let rows = viewport(
                    request,
                    window.first,
                    window.count,
                    window.rejected,
                    self.scans != 0,
                    window.len,
                    |i| window.rows.get(i)?.as_ref().map(|entry| entry.row),
                );
                let need_page = rows.index != 0
                    && rows.index >= window.first.saturating_add(window.len as u16)
                    && self.scans == 0;
                if need_page {
                    self.after = self.window.rows[PAGE - 2];
                    self.building = Window {
                        first: self.window.first.saturating_add((PAGE - 1) as u16),
                        ..Window::EMPTY
                    };
                    self.scans = BOTH;
                } else if rows.index != 0 && rows.index < window.first && self.scans == 0 {
                    self.restart();
                }
                eq.set_rows(
                    request,
                    Rows {
                        scanning: self.scans != 0,
                        ..rows
                    },
                )
            }
        }
    }

    fn reply(&mut self, eq: &mut Equalizer, result: StorageResult) -> bool {
        self.request
            .take()
            .is_some_and(|request| eq.storage_result(request.token, result))
    }

    fn choose(&self, id: Id) -> Option<Choice> {
        let Id::Imported(id) = id else { return None };
        self.window
            .rows
            .iter()
            .chain(self.building.rows.iter())
            .flatten()
            .find(|entry| entry.row.id == Id::Imported(id))
            .and_then(|entry| {
                entry.original().ok().map(|original| Choice {
                    reference: reference(original),
                    original: Some(original),
                    row: entry.row,
                })
            })
            .or_else(|| self.last_import.filter(|choice| choice.reference.id == id))
            .or_else(|| {
                self.users
                    .iter()
                    .flatten()
                    .filter_map(|saved| saved.original)
                    .find(|original| original.medium != store::Medium::BuiltIn && original.id == id)
                    .map(placeholder)
            })
    }

    fn original(&self, id: Id) -> Option<store::Original> {
        match id {
            Id::BuiltIn(index) => Some(store::Original {
                medium: store::Medium::BuiltIn,
                id: u32::from(index),
                volume: 0,
                path: 0,
                length: 0,
                content: 0,
            }),
            Id::Imported(id) => self
                .selected_import
                .filter(|original| original.id == id)
                .or_else(|| self.choose(Id::Imported(id)).map(|choice| choice.reference)),
            Id::User(_) => None,
        }
    }

    fn storage_request(&mut self, eq: &mut Equalizer, now_us: u64) -> bool {
        if let Some(request) = self.request {
            if eq.storage_pending(request.token) {
                return false;
            }
            self.request = None;
            self.read = None;
            if matches!(self.job, Some(Job::Find(_) | Job::Read(_))) {
                if self.pending {
                    self.restart_pending = true;
                } else {
                    self.cancel();
                }
            }
        }
        let Some(request) = eq.take_storage_request() else {
            return false;
        };
        if self.boot.take().is_some()
            && !self.pending
            && matches!(self.job, Some(Job::Find(_) | Job::Read(_)))
        {
            self.cancel();
        }
        self.request = Some(request);
        self.request_at = now_us;
        match request.op {
            StorageOp::Rescan => {
                self.restart();
                self.reply(eq, StorageResult::Done)
            }
            StorageOp::Read(Id::User(id)) => {
                let saved = self
                    .users
                    .iter()
                    .flatten()
                    .find(|saved| saved.id == id)
                    .copied();
                self.reply(
                    eq,
                    saved.map_or(error(b"PRESET MISSING"), |saved| {
                        StorageResult::Preset(user(saved))
                    }),
                )
            }
            StorageOp::Read(Id::BuiltIn(index)) => {
                self.reply(eq, StorageResult::Preset(built_in(index)))
            }
            StorageOp::Read(id @ Id::Imported(_)) => {
                if let Some(entry) = self
                    .window
                    .rows
                    .iter()
                    .chain(self.building.rows.iter())
                    .flatten()
                    .find(|entry| entry.row.id == id)
                    && let Err(reason) = entry.data
                {
                    return self.reply(eq, rejected(reason));
                }
                if !self.pending {
                    self.cancel();
                }
                self.read = self.choose(id);
                if self.read.is_none() {
                    return self.reply(eq, error(b"SOURCE MISSING"));
                }
                false
            }
            _ => false,
        }
    }

    fn scan_done(&mut self, source: Medium) {
        self.scans &= !flag(source);
        if self.scans == 0 {
            self.window = self.building;
        }
    }

    fn import_done(
        &mut self,
        eq: &mut Equalizer,
        preset: Option<Preset>,
        failure: StorageResult,
    ) -> bool {
        if self.read.take().is_some() {
            return self.reply(eq, preset.map_or(failure, StorageResult::Preset));
        }
        if let Some(boot) = self.boot.take()
            && let Some(mut preset) = preset
        {
            if let Some(preamp) = boot.preamp {
                preset.profile.preamp = preamp;
                preset.missing_preamp = false;
            }
            // A record without an explicitly chosen trim cannot reactivate a
            // file that required a preamp choice.
            self.selected_import = Some(boot.choice.reference);
            eq.restore(
                Some(preset),
                boot.selection.enabled && !preset.missing_preamp,
                policy(boot.selection.policy),
            );
            return true;
        }
        false
    }

    fn unavailable(&mut self, eq: &mut Equalizer, source: Medium) -> bool {
        self.cancel();
        self.scan_done(source);
        if self
            .read
            .or_else(|| self.boot.map(|boot| boot.choice))
            .is_some_and(|choice| medium(choice.reference.medium) == Some(source))
        {
            return self.import_done(eq, None, error(b"SOURCE MISSING"));
        }
        false
    }

    #[inline(never)]
    fn poll_on(
        &mut self,
        eq: &mut Equalizer,
        source: Medium,
        volume: &mut Volume,
        rate: u32,
    ) -> (bool, bool) {
        let choice = self
            .read
            .or_else(|| self.boot.map(|restore| restore.choice))
            .filter(|choice| medium(choice.reference.medium) == Some(source));
        if !self.pending && matches!(self.job, Some(Job::Scan)) && choice.is_some() {
            self.cancel();
        }
        let mount = Mount {
            source,
            generation: self.generation,
        };
        let step = if self.job.is_none() {
            let (job, result) = match choice {
                Some(choice) => match choice.original {
                    Some(original) => (
                        Job::Read(choice),
                        self.worker.import(mount, volume, original, rate),
                    ),
                    None => (Job::Find(choice.reference), self.worker.scan(mount, volume)),
                },
                None if self.scans & flag(source) != 0 => {
                    (Job::Scan, self.worker.scan(mount, volume))
                }
                None => return (false, false),
            };
            self.job = Some(job);
            result.map(|()| Step::Pending)
        } else {
            self.worker.poll(mount, volume, &mut self.bytes)
        };
        self.pending = matches!(
            step,
            Err(Failure::Fat(fat::Error::Device(StreamingError::Pending)))
        );
        if self.pending {
            return (false, false);
        }
        if self.restart_pending && !matches!(step, Err(Failure::Fat(fat::Error::Device(_)))) {
            self.cancel();
            return (false, false);
        }
        match step {
            Ok(Step::Pending) => (false, false),
            Ok(Step::Row(found)) => {
                let row = ImportRow {
                    row: Row {
                        id: Id::Imported(location_id(found.location)),
                        name: name(self.worker.name()),
                        volume: tag(source),
                        valid: found.result.is_ok(),
                    },
                    location: found.location,
                    data: found
                        .result
                        .map(|original| (original.content, original.bytes)),
                };
                if let Some(Job::Find(wanted)) = self.job {
                    if let Ok(original) = row.original()
                        && reference(original) == wanted
                    {
                        let found = Choice {
                            reference: wanted,
                            original: Some(original),
                            row: row.row,
                        };
                        if self.read.is_some() {
                            self.read = Some(found);
                        } else if let Some(boot) = &mut self.boot {
                            boot.choice = found;
                        }
                        self.cancel();
                    }
                } else {
                    self.building.add(row, self.after);
                }
                (false, false)
            }
            Ok(Step::Done) => {
                let import = matches!(self.job, Some(Job::Find(_)));
                self.cancel();
                if import {
                    (self.import_done(eq, None, error(b"SOURCE CHANGED")), false)
                } else {
                    self.scan_done(source);
                    (false, false)
                }
            }
            Ok(Step::Imported(import)) => (self.complete_import(eq, import), false),
            Err(failure) => {
                let failed = matches!(failure, Failure::Fat(fat::Error::Device(_)));
                let import = !matches!(self.job, Some(Job::Scan));
                self.cancel();
                if import {
                    (self.import_done(eq, None, discovery_error(failure)), failed)
                } else {
                    self.scan_done(source);
                    (false, failed)
                }
            }
        }
    }

    // Build the editor preset after the FAT step has returned.
    #[inline(never)]
    fn complete_import(&mut self, eq: &mut Equalizer, import: Import) -> bool {
        let Some(Job::Read(choice)) = self.job else {
            return false;
        };
        self.cancel();
        self.last_import = Some(choice);
        let (profile, missing_preamp) = match import {
            Import::Ready(profile) => (profile, false),
            Import::MissingPreamp(bands) => (Profile { bands, preamp: 0 }, true),
        };
        let mut path = [0; 64];
        path[..4].copy_from_slice(b"/EQ/");
        path[4..36].copy_from_slice(&choice.row.name);
        self.import_done(
            eq,
            Some(Preset {
                row: choice.row,
                profile,
                original: None,
                missing_preamp,
                filters: profile.bands.iter().filter(|band| band.enabled).count() as u8,
                path,
            }),
            error(b"SOURCE MISSING"),
        )
    }
}

impl Slot {
    #[inline(never)]
    pub(crate) fn peq_boot(&mut self, ui: &mut Ui) {
        if self.peq.is_some() || !self.arena_ready() {
            return;
        }
        // SAFETY: the idle proof admitted the arena; this initializes the
        // PEQ tail once, disjoint from the catalog prefix.
        #[expect(unsafe_code)]
        let lib = unsafe { Library::attach((&raw mut super::__catalog_start).cast()) };
        let eq = ui.equalizer();
        let loaded = super::peq_store::with_store(self, |store| {
            let selection = store.selection();
            lib.refresh_users(store);
            let preset = match selection.source {
                Selected::None => None,
                Selected::BuiltIn(index) => Some(built_in(index)),
                Selected::User(id) => Some(store.preset(id).map_or_else(
                    |_| {
                        preset(
                            Row {
                                id: Id::User(id),
                                name: label(b"Missing preset"),
                                volume: [0; 4],
                                valid: false,
                            },
                            Profile::FLAT,
                            None,
                        )
                    },
                    user,
                )),
                Selected::Imported(reference) => {
                    let choice = placeholder(reference);
                    lib.boot = Some(Restore {
                        choice,
                        selection,
                        preamp: store.selection_preamp(),
                    });
                    Some(preset(choice.row, Profile::FLAT, None))
                }
            };
            Ok((selection, preset, store.selection_preamp()))
        });
        let (selection, mut preset, preamp) = loaded.unwrap_or_default();
        if let (Some(preset), Some(preamp)) = (&mut preset, preamp) {
            if preset.row.valid {
                preset.profile.preamp = preamp;
            }
        }
        lib.confirmed = selection;
        eq.restore(preset, selection.enabled, policy(selection.policy));
        self.peq = Some(lib);
    }

    pub(crate) fn peq_preference(&mut self, id: Id, profile: Profile, enabled: bool, mode: Policy) {
        let Some(lib) = self.peq.as_mut() else { return };
        if lib.boot.take().is_some()
            && !lib.pending
            && matches!(lib.job, Some(Job::Find(_) | Job::Read(_)))
        {
            lib.cancel();
        }
        let source = match id {
            Id::BuiltIn(index) => Selected::BuiltIn(index),
            Id::User(id) => Selected::User(id),
            Id::Imported(id) => {
                let Some(original) = lib
                    .last_import
                    .filter(|choice| choice.reference.id == id)
                    .map(|choice| choice.reference)
                    .or_else(|| lib.original(Id::Imported(id)))
                else {
                    return;
                };
                lib.selected_import = Some(original);
                Selected::Imported(original)
            }
        };
        lib.confirmed = Selection {
            source,
            enabled,
            policy: stored_policy(mode),
        };
        lib.preference = Some((lib.confirmed, profile.preamp));
        lib.preference_error = false;
        lib.retry_at = 0;
    }

    /// A failed preference commit remains queued with a bounded retry delay.
    /// The preference error can be surfaced independently of UI operation tokens.
    pub(crate) fn peq_preference_failed(&self) -> bool {
        self.peq.as_ref().is_some_and(|lib| lib.preference_error)
    }

    pub(crate) fn peq_rescan(&mut self) {
        self.peq_mount_changed();
        if let Some(lib) = &mut self.peq {
            lib.reload_users = true;
        }
    }

    pub(super) fn peq_mount_changed(&mut self) {
        if let Some(lib) = self.peq.as_mut() {
            lib.mount_changed();
        }
    }

    #[inline(never)]
    pub(crate) fn peq_service(&mut self, ui: &mut Ui, now_us: u64, rate: u32) -> bool {
        let idle = !self.native_busy() && self.audio_released();
        if !(self.session.owns(SessionMode::Control) || self.session.owns(SessionMode::Music)) {
            return false;
        }
        let Some(mut lib) = self.peq.take() else {
            if self.arena.is_some_and(|proof| proof.is_err()) {
                let eq = ui.equalizer();
                if let Some(request) = eq.take_storage_request() {
                    return eq.storage_result(request.token, error(b"EQ STORAGE UNAVAILABLE"));
                }
            }
            return false;
        };
        // The Music screen is free to start a track before background import
        // validation finishes. Do not replace a draft when the editor opens.
        if ui.equalizer_open()
            && lib.boot.take().is_some()
            && matches!(lib.job, Some(Job::Find(_) | Job::Read(_)))
        {
            if lib.pending {
                lib.restart_pending = true;
            } else {
                lib.cancel();
            }
        }
        let mut dirty = lib.storage_request(ui.equalizer(), now_us);
        let connected = inserted();
        let primary = self
            .media
            .as_ref()
            .and_then(|m| m.volume.as_ref())
            .map(|volume| {
                if volume.device().internal() {
                    Medium::Internal
                } else {
                    Medium::Sd
                }
            });
        if lib.media_inserted != connected {
            lib.media_inserted = connected;
            lib.restart();
        }
        let source = if ui.music_open() && lib.job.is_none() {
            primary
                .filter(|source| lib.scans & flag(*source) != 0)
                .or_else(|| lib.wanted())
        } else {
            lib.wanted()
        };
        if !idle {
            if let Some(choice) = lib.read
                && (primary != medium(choice.reference.medium)
                    || primary != Some(Medium::Sd)
                    || now_us.saturating_sub(lib.request_at) >= 2_000_000)
            {
                if lib.pending {
                    lib.restart_pending = true;
                } else {
                    lib.cancel();
                }
                dirty |= lib.import_done(ui.equalizer(), None, error(b"STOP AND RETRY READ"));
            }
            if let Some(request) = lib.request.filter(|request| mutating(request.op)) {
                let result = if primary == Some(Medium::Sd)
                    && (!matches!(request.op, StorageOp::Delete(_)) || lib.preference.is_none())
                    && lib.aux_source.is_none()
                    && !lib.pending
                {
                    super::peq_store::with_playback_store(self, ui, |store| {
                        lib.mutate(request, store)
                    })
                } else {
                    Err(super::peq_store::AccessError::Busy)
                };
                if result.as_ref().err() != Some(&super::peq_store::AccessError::Busy)
                    || primary != Some(Medium::Sd)
                    || now_us.saturating_sub(lib.request_at) >= 350_000
                {
                    dirty |= lib.mutation_result(ui.equalizer(), result);
                }
            }
        } else {
            if lib.preference.is_some() && now_us >= lib.retry_at
                || lib
                    .request
                    .is_some_and(|request| !matches!(request.op, StorageOp::Read(Id::Imported(_))))
            {
                if self.peq_release_aux(&mut lib) {
                    dirty |= self.peq_store_step(&mut lib, ui.equalizer(), now_us);
                } else {
                    dirty |= lib.reply(ui.equalizer(), error(b"STORAGE RETIRE FAILED"));
                }
            } else if lib.reload_users {
                if self.peq_release_aux(&mut lib) {
                    let _ = super::peq_store::with_store(self, |store| {
                        lib.refresh_users(store);
                        Ok(())
                    });
                }
                lib.reload_users = false;
            } else if let Some(source) = source {
                if primary == Some(source) {
                    if self.peq_release_aux(&mut lib)
                        && let Some(volume) = self.media.as_mut().and_then(|m| m.volume.as_mut())
                    {
                        dirty |= lib
                            .poll_on(ui.equalizer(), source, volume, rate_or_default(rate))
                            .0;
                    }
                } else if !ui.music_open() {
                    if lib.aux_source != Some(source)
                        && self.peq_release_aux(&mut lib)
                        && !self.peq_open_aux(&mut lib, source, primary)
                    {
                        dirty |= lib.unavailable(ui.equalizer(), source);
                    }
                    // SAFETY: the sole auxiliary volume is borrowed for this poll.
                    #[expect(unsafe_code)]
                    let aux = unsafe { &mut *lib.aux_volume.as_ptr() };
                    if let Some(volume) = aux {
                        let (changed, failed) =
                            lib.poll_on(ui.equalizer(), source, volume, rate_or_default(rate));
                        dirty |= changed;
                        if failed || lib.wanted() != Some(source) {
                            self.peq_release_aux(&mut lib);
                        }
                    }
                } else {
                    self.peq_release_aux(&mut lib);
                }
            }
        }
        dirty |= lib.list(ui.equalizer());
        self.peq = Some(lib);
        dirty
            | ui.equalizer()
                .set_preference_failed(self.peq_preference_failed())
    }

    fn peq_store_step(&mut self, lib: &mut Library, eq: &mut Equalizer, now_us: u64) -> bool {
        // Commit acknowledged disable/selection before a later delete. Atomic
        // Save commits the new profile and its selection in one manifest.
        if let Some((selection, preamp)) = lib.preference
            && now_us >= lib.retry_at
        {
            match super::peq_store::with_store(self, |store| {
                store.select_with_preamp(selection, Some(preamp))
            }) {
                Ok(()) => {
                    lib.preference = None;
                    lib.preference_error = false;
                }
                Err(_) => {
                    lib.preference_error = true;
                    lib.retry_at = now_us.saturating_add(60_000_000);
                }
            }
            return true;
        }
        let Some(request) = lib.request else {
            return false;
        };
        let result = super::peq_store::with_store(self, |store| lib.mutate(request, store));
        lib.mutation_result(eq, result)
    }

    // The power owner calls this after audio retirement, before closing the
    // last Internal-capable session. A failed confirmed write blocks cutoff.
    pub(crate) fn peq_finish_storage(&mut self, ui: &mut Ui, now_us: u64) -> bool {
        let Some(lib) = self.peq.take() else {
            return true;
        };
        let eq = ui.equalizer();
        lib.storage_request(eq, now_us);
        let ready = if self.peq_release_aux(lib) {
            if lib.preference.is_some() {
                lib.retry_at = 0;
                self.peq_store_step(lib, eq, now_us);
            }
            if lib.preference.is_none() && lib.request.is_some_and(|request| mutating(request.op)) {
                self.peq_store_step(lib, eq, now_us);
            }
            lib.preference.is_none() && !eq.write_pending()
        } else {
            false
        };
        self.peq = Some(lib);
        ready
    }
}

fn mutating(op: StorageOp) -> bool {
    matches!(
        op,
        StorageOp::Save { .. } | StorageOp::Rename { .. } | StorageOp::Delete(_)
    )
}

impl Library {
    #[inline(never)]
    fn mutate<D: opendac_board::preferences::Storage>(
        &self,
        request: StorageRequest,
        store: &mut Store<'_, D>,
    ) -> Result<Mutation, Error> {
        match request.op {
            StorageOp::Save {
                id,
                original,
                mut name,
                profile,
            } => {
                let id = id.map(user_id).transpose()?;
                let original = original
                    .map(|id| self.original(id).ok_or(Error::Missing))
                    .transpose()?;
                if name[0] == 0 {
                    name = unused_name(store)?;
                }
                let saved = store.save(
                    id,
                    original,
                    name,
                    profile,
                    Some((self.confirmed.enabled, self.confirmed.policy)),
                )?;
                Ok(Mutation::Saved(saved, store.selection()))
            }
            StorageOp::Rename { id, name } => {
                Ok(Mutation::Renamed(store.rename(user_id(id)?, name)?))
            }
            StorageOp::Delete(id) => {
                let id = user_id(id)?;
                store.delete(id)?;
                Ok(Mutation::Deleted(id, store.selection()))
            }
            _ => Err(Error::Invalid),
        }
    }

    fn mutation_result(
        &mut self,
        eq: &mut Equalizer,
        result: Result<Mutation, super::peq_store::AccessError>,
    ) -> bool {
        let response = match result {
            Ok(Mutation::Saved(saved, selection)) => {
                self.confirmed = selection;
                self.preference = None;
                self.preference_error = false;
                self.cache_user(saved);
                StorageResult::Preset(user(saved))
            }
            Ok(Mutation::Renamed(saved)) => {
                self.cache_user(saved);
                StorageResult::Preset(user(saved))
            }
            Ok(Mutation::Deleted(id, selection)) => {
                if self.confirmed.source == Selected::User(id) {
                    self.confirmed = selection;
                    self.preference = None;
                    self.preference_error = false;
                }
                if let Some(slot) = self
                    .users
                    .iter_mut()
                    .find(|slot| slot.is_some_and(|p| p.id == id))
                {
                    *slot = None;
                }
                StorageResult::Done
            }
            Err(error) => store_error(error),
        };
        self.reply(eq, response)
    }
}

impl Slot {
    #[inline(never)]
    fn peq_open_aux(&mut self, lib: &mut Library, source: Medium, primary: Option<Medium>) -> bool {
        if self.session.blocked() {
            return false;
        }
        let card = lib.aux_card;
        match source {
            Medium::Internal => {
                let Some(device) = Internal::open() else {
                    return false;
                };
                *card.borrow_mut() = Some(storage::Source::Internal(device));
            }
            Medium::Sd => {
                if !inserted() {
                    return false;
                }
                // SD reset is shared with SDMMC1. Park Internal before touching
                // it and restore the original FAT view after retiring SD.
                if primary == Some(Medium::Internal)
                    && let Some(media) = self.media.as_mut()
                {
                    if super::shutdown_card(media.native_card).is_err() {
                        self.session.release(false);
                        return false;
                    }
                    lib.parked_internal = true;
                }
                let mut host = Controller::new(Bus::new());
                host.require_checked_retirement();
                if host.prepare().is_err() {
                    if host.retirement_failed() {
                        self.session.release(false);
                    }
                    self.peq_release_aux(lib);
                    return false;
                }
                let mut sd = match OwnedCard::init_owned(host, sd::NATIVE_LIMITS) {
                    Ok(sd) => sd,
                    Err((_, mut host)) => {
                        if host.power_off_checked().is_err() {
                            self.session.release(false);
                        }
                        self.peq_release_aux(lib);
                        return false;
                    }
                };
                if sd.start_removable().is_err() {
                    if sd.into_host().power_off_checked().is_err() {
                        self.session.release(false);
                    }
                    self.peq_release_aux(lib);
                    return false;
                }
                super::install_card(card, sd);
            }
        }
        lib.aux_source = Some(source);
        // SAFETY: the prior auxiliary mount was released.
        #[expect(unsafe_code)]
        let aux = unsafe { &mut *lib.aux_volume.as_ptr() };
        if Volume::mount_into(
            Disk {
                card,
                browsing: Cell::new(false),
                playback_sd_peak: Cell::new(u32::MAX),
                playback_sd_start: Cell::new(u32::MAX),
            },
            aux,
        )
        .is_err()
        {
            self.peq_release_aux(lib);
            return false;
        }
        true
    }

    /// Retire the independent idle volume before clocks, USB, or primary
    /// media ownership change. Keep the main Files cursor and catalog.
    pub(crate) fn peq_quiesce(&mut self) -> bool {
        let Some(mut lib) = self.peq.take() else {
            return !self.session.blocked();
        };
        let released = self.peq_release_aux(&mut lib);
        self.peq = Some(lib);
        released
    }

    #[inline(never)]
    fn peq_release_aux(&mut self, lib: &mut Library) -> bool {
        if let Some(source) = lib.aux_source.take() {
            // SAFETY: there is no outstanding borrow across service calls.
            #[expect(unsafe_code)]
            unsafe {
                *lib.aux_volume.as_ptr() = None;
            };
            let released = super::shutdown_card(lib.aux_card).is_ok();
            if !released {
                self.session.release(false);
            }
            if lib
                .worker
                .job_mount()
                .is_some_and(|mount| mount.source == source)
            {
                lib.mount_changed();
            }
        }
        if core::mem::take(&mut lib.parked_internal)
            && !self.session.blocked()
            && let Some(media) = self.media.as_mut()
        {
            if let Some(device) = Internal::open() {
                *media.native_card.borrow_mut() = Some(storage::Source::Internal(device));
                if let Some(volume) = &mut media.volume {
                    volume.invalidate_cache();
                }
            } else {
                self.session.release(false);
            }
        }
        !self.session.blocked()
    }
}

impl Library {
    pub(super) fn playback_pending(&self) -> bool {
        self.pending
    }

    /// Called only from native_service, after pumping audio and checking
    /// track/stop/card state. A previously submitted PEQ sector owns SD
    /// until its cursor receives it or retirement is verified.
    pub(super) fn playback_poll(
        &mut self,
        ui: &mut Ui,
        volume: &mut Volume,
        admitted: bool,
    ) -> (bool, bool) {
        if volume.device().internal() {
            return (false, false);
        }
        let pending = volume
            .device()
            .card
            .borrow()
            .as_ref()
            .and_then(storage::Source::pending_lba)
            .is_some();
        if self.pending && !admitted {
            let result = volume
                .device()
                .card
                .borrow_mut()
                .as_mut()
                .map(storage::Source::retire_read);
            self.pending = matches!(result, Some(Err(StreamingError::Pending)));
            return (false, matches!(result, Some(Err(StreamingError::Sd(_)))));
        }
        if !admitted || pending && !self.pending || volume.device().browsing.get() {
            return (false, false);
        }
        if matches!(self.job, Some(Job::Scan))
            && self
                .worker
                .job_mount()
                .is_some_and(|mount| mount.source != Medium::Sd)
            && !self.pending
        {
            self.restart();
        }
        if self
            .worker
            .job_mount()
            .is_some_and(|mount| mount.source != Medium::Sd)
        {
            return (false, false);
        }
        if self.boot.is_some() && !self.pending {
            if matches!(self.job, Some(Job::Find(_) | Job::Read(_))) {
                self.cancel();
            }
            return (false, false);
        }
        volume.device().browsing.set(true);
        // Supported local rates are all above twice the largest allowed
        // center. The engine validates again at the actual output rate.
        let result = self.poll_on(ui.equalizer(), Medium::Sd, volume, RATE);
        volume.device().browsing.set(false);
        result
    }
}

const fn rate_or_default(rate: u32) -> u32 {
    if rate == 0 { RATE } else { rate }
}

fn user_id(id: Id) -> Result<u32, Error> {
    match id {
        Id::User(id) => Ok(id),
        _ => Err(Error::Invalid),
    }
}

#[inline(never)]
fn unused_name<D: opendac_board::preferences::Storage>(
    store: &mut Store<'_, D>,
) -> Result<[u8; 32], Error> {
    let mut used = 0u32;
    for i in 0..store::CAPACITY {
        if let Some(preset) = store.preset_at(i)?
            && preset.name[..5].eq_ignore_ascii_case(b"User ")
            && preset.name[5..7].iter().all(u8::is_ascii_digit)
            && preset.name[7] == 0
        {
            let number = (preset.name[5] - b'0') * 10 + preset.name[6] - b'0';
            if number <= store::CAPACITY as u8 + 1 {
                used |= 1 << number;
            }
        }
    }
    let number = (used | 1).trailing_ones() as u8;
    let mut name = label(b"User 00");
    name[5] += number / 10;
    name[6] += number % 10;
    Ok(name)
}

fn name(source: peq::Name<'_>) -> [u8; 32] {
    struct Label {
        bytes: [u8; 32],
        used: usize,
    }
    impl Write for Label {
        fn write_str(&mut self, value: &str) -> fmt::Result {
            let mut end = (self.bytes.len() - self.used).min(value.len());
            while !value.is_char_boundary(end) {
                end -= 1;
            }
            self.bytes[self.used..self.used + end].copy_from_slice(&value.as_bytes()[..end]);
            self.used += end;
            if end != value.len() {
                return Err(fmt::Error);
            }
            Ok(())
        }
    }
    let mut text = Label {
        bytes: [0; 32],
        used: 0,
    };
    let _ = write!(text, "{source}");
    text.bytes
}

fn label(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    out[..bytes.len()].copy_from_slice(bytes);
    out
}

fn preset(row: Row, profile: Profile, original: Option<Id>) -> Preset {
    Preset {
        row,
        profile,
        original,
        missing_preamp: false,
        filters: 0,
        path: [0; 64],
    }
}

fn built_in(index: u8) -> Preset {
    let name = NAMES
        .get(usize::from(index))
        .map_or(b"Flat".as_slice(), |name| name.as_bytes());
    preset(
        Row {
            id: Id::BuiltIn(index),
            name: label(name),
            volume: [0; 4],
            valid: true,
        },
        builtin(index.into()),
        None,
    )
}

fn user(user: store::Preset) -> Preset {
    let original = user.original.map(|original| match original.medium {
        store::Medium::BuiltIn => Id::BuiltIn(original.id as u8),
        _ => Id::Imported(original.id),
    });
    preset(user_row(&user), user.profile, original)
}

fn user_row(user: &store::Preset) -> Row {
    Row {
        id: Id::User(user.id),
        name: user.name,
        volume: [0; 4],
        valid: true,
    }
}

fn placeholder(reference: store::Original) -> Choice {
    Choice {
        reference,
        original: None,
        row: Row {
            id: Id::Imported(reference.id),
            name: label(b"Unavailable source"),
            volume: medium(reference.medium).map_or([0; 4], tag),
            valid: false,
        },
    }
}

const fn tag(source: Medium) -> [u8; 4] {
    match source {
        Medium::Internal => *b"INT\0",
        Medium::Sd => *b"SD\0\0",
    }
}

fn medium(source: store::Medium) -> Option<Medium> {
    match source {
        store::Medium::Internal => Some(Medium::Internal),
        store::Medium::Sd => Some(Medium::Sd),
        store::Medium::BuiltIn => None,
    }
}

fn fold(value: u64) -> u32 {
    value as u32 ^ (value >> 32) as u32
}

fn volume_id(location: Location) -> u32 {
    location
        .card_id
        .into_iter()
        .flatten()
        .fold(location.serial, |hash, word| {
            hash.rotate_left(5).wrapping_mul(0x0100_0193) ^ word
        })
}

fn location_id(location: Location) -> u32 {
    volume_id(location).rotate_left(11)
        ^ fold(location.path).wrapping_mul(0x0100_0193)
        ^ u32::from(flag(location.source))
}

fn reference(original: Original) -> store::Original {
    store::Original {
        id: location_id(original.location),
        medium: match original.location.source {
            Medium::Internal => store::Medium::Internal,
            Medium::Sd => store::Medium::Sd,
        },
        volume: volume_id(original.location),
        path: fold(original.location.path),
        length: original.bytes,
        content: fold(original.content),
    }
}

fn policy(mode: store::Policy) -> Policy {
    match mode {
        store::Policy::Manual => Policy::Manual,
        store::Policy::Auto => Policy::Auto,
        store::Policy::Once => Policy::Once,
    }
}

fn stored_policy(mode: Policy) -> store::Policy {
    match mode {
        Policy::Manual => store::Policy::Manual,
        Policy::Auto => store::Policy::Auto,
        Policy::Once => store::Policy::Once,
    }
}

fn error(reason: &'static [u8]) -> StorageResult {
    StorageResult::Error { reason, line: 0 }
}

fn store_error(failure: super::peq_store::AccessError) -> StorageResult {
    error(match failure {
        super::peq_store::AccessError::Busy => b"STOP AND RETRY SAVE",
        super::peq_store::AccessError::Retire => b"STORAGE RETIRE FAILED",
        super::peq_store::AccessError::Store(error) => match error {
            Error::Storage => b"INTERNAL I/O FAILED",
            Error::Corrupt => b"PRESET STORE DAMAGED",
            Error::Full => b"INTERNAL FULL",
            Error::NameTaken => b"NAME ALREADY USED",
            Error::Invalid => b"INVALID PRESET",
            Error::Missing => b"PRESET MISSING",
            Error::DisableFirst => b"DISABLE FIRST",
        },
    })
}

fn rejected(reason: Rejection) -> StorageResult {
    match reason {
        Rejection::Empty => error(b"EMPTY EQ FILE"),
        Rejection::TooLarge => error(b"EQ FILE TOO LARGE"),
        Rejection::Chain => error(b"INVALID FILE CHAIN"),
        Rejection::Text { line, slot, reason } => StorageResult::Error {
            reason: match reason {
                Reason::Encoding => b"INVALID TEXT",
                Reason::Syntax => b"INVALID SYNTAX",
                Reason::UnknownCommand => b"UNKNOWN COMMAND",
                Reason::DuplicatePreamp => b"DUPLICATE PREAMP",
                Reason::UnsupportedKind => b"UNSUPPORTED FILTER",
                Reason::AmbiguousShelf => b"AMBIGUOUS SHELF",
                Reason::SlotOrder => b"FILTER SLOT ORDER",
                Reason::TooManySlots => b"TOO MANY SLOTS",
                Reason::InvalidNumber(_) => b"INVALID NUMBER",
                Reason::Precision(_) => b"INVALID PRECISION",
                Reason::Range(_) => b"OUT OF RANGE",
                Reason::Nyquist => b"FREQUENCY TOO HIGH",
            },
            line: line.or(slot).unwrap_or(0) as u16,
        },
    }
}

fn discovery_error(failure: Failure<DiskError>) -> StorageResult {
    match failure {
        Failure::Rejected(reason) => rejected(reason),
        Failure::Missing => error(b"SOURCE MISSING"),
        Failure::Changed | Failure::StaleMount => error(b"SOURCE CHANGED"),
        Failure::AmbiguousPath => error(b"DUPLICATE EQ PATH"),
        Failure::Fat(_) => error(b"EQ READ FAILED"),
    }
}
