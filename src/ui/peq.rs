//! Nano equalizer controls. Audio, coefficient design and storage belong to the caller.

use super::{Event, offset_index};
use crate::peq::{Kind, NAMES, Profile, builtin};

/// Stable across rescans. Imported and user IDs are assigned by storage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Id {
    BuiltIn(u8),
    Imported(u32),
    User(u32),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Policy {
    #[default]
    Manual,
    Auto,
    Once,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SignalState {
    #[default]
    Off,
    On,
    Dry,
    Skip,
    Error,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EngineState {
    pub revision: u32,
    pub signal: SignalState,
    pub rate: u32,
    pub trim: i16,
    /// Required attenuation in tenths, including reserve if known.
    pub required: Option<u16>,
    pub risk: bool,
    pub clip: bool,
    pub reason: &'static [u8],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EngineRequest {
    pub revision: u32,
    pub profile: Profile,
    pub enabled: bool,
    pub dry: bool,
    pub policy: Policy,
    /// Until explicitly confirmed, retain any stronger safety attenuation.
    /// Never publish a transition that cannot meet this constraint.
    pub allow_increase: bool,
    /// Persist only on a confirmed change, never for auditions or draft previews.
    pub preference: Option<Id>,
}

/// A graph request is independent of the audible engine configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CurveRequest {
    pub revision: u32,
    pub profile: Profile,
    pub rate: u32,
    /// Isolate the stored shape, including for disabled slots.
    pub band_only: Option<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    BuiltIn,
    Imported,
    User,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Row {
    pub id: Id,
    pub name: [u8; 32],
    /// Short discriminator supplied by storage, such as SD or INT.
    pub volume: [u8; 4],
    pub valid: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ListRequest {
    pub source: Source,
    /// Index in the source menu, including New or Rescan at index 0.
    pub index: u16,
    pub anchor: Option<Id>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rows {
    pub index: u16,
    pub first: u16,
    /// Count of physical rows, excluding the New or Rescan action.
    pub count: u16,
    pub rejected: u16,
    pub rows: [Option<Row>; 3],
    pub scanning: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StorageOp {
    Read(Id),
    Rescan,
    Save {
        id: Option<Id>,
        original: Option<Id>,
        name: [u8; 32],
        profile: Profile,
    },
    Rename {
        id: Id,
        name: [u8; 32],
    },
    Delete(Id),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StorageRequest {
    pub token: u32,
    pub op: StorageOp,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Preset {
    pub row: Row,
    pub profile: Profile,
    pub original: Option<Id>,
    pub missing_preamp: bool,
    pub filters: u8,
    pub path: [u8; 64],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StorageResult {
    Preset(Preset),
    Done,
    Error { reason: &'static [u8], line: u16 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Screen {
    Overview,
    Sources,
    Presets,
    Bands,
    Graph,
    Inspector,
    Curve,
    Number,
    Preamp,
    Compare,
    Manage,
    Name,
    Details,
    Prompt,
    Error,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Field {
    Hz,
    Gain,
    Q,
    Kind,
    Preamp,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Action {
    Exit,
    Apply,
    Toggle,
    Reset,
    Delete,
    Restore,
    New,
    Trim,
}

pub(super) const OVERVIEW: &[&[u8]] = &[
    b"", b"PRESETS", b"EDIT", b"PREAMP", b"GRAPH", b"SAVE", b"MANAGE", b"COMPARE", b"",
];
pub(super) const FIELDS: &[&[u8]] = &[
    b"FREQUENCY",
    b"GAIN",
    b"Q",
    b"TYPE",
    b"ENABLED",
    b"CURVE",
    b"RESET BAND",
    b"DONE",
];
pub(super) const SOURCES: &[&[u8]] = &[b"BUILT IN", b"IMPORTED", b"MY PRESETS"];
pub(super) const HEADROOM: &[&[u8]] = &[b"AUTO", b"APPLY ONCE", b"MANUAL"];
pub(super) const MANAGE: &[&[u8]] = &[
    b"SAVE AS",
    b"DUPLICATE",
    b"RENAME",
    b"RESTORE ORIGINAL",
    b"DELETE",
];
pub(super) const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 -";

pub struct Equalizer {
    pub(super) available: bool,
    pub(super) screen: Screen,
    pub(super) focus: usize,
    pub(super) overview: usize,
    pub(super) inspector: usize,
    pub(super) selector: Screen,
    pub(super) source: Source,
    last_source: Option<Source>,
    pub(super) rows: Rows,
    anchor: Option<Id>,
    pub(super) slot: usize,
    pub(super) field: Field,
    pub(super) value: i32,
    pub(super) initial: i32,
    pub(super) live_preview: bool,
    previewing: bool,
    pub(super) range: usize,
    pub(super) band_only: bool,
    pub(super) saved: Profile,
    pub(super) draft: Profile,
    pub(super) active: Row,
    original: Option<Id>,
    pub(super) enabled: bool,
    dry: bool,
    compare_start: bool,
    policy: Policy,
    prior_policy: Policy,
    pub(super) engine: EngineState,
    engine_revision: u32,
    engine_pending: Option<EngineRequest>,
    curve_revision: u32,
    curve_sent: u32,
    curve_age: u16,
    pub(super) curve: Option<[i16; 124]>,
    pub(super) centers: [u8; 10],
    pub(super) confirmation: Action,
    pub(super) return_screen: Screen,
    pub(super) return_focus: usize,
    pub(super) candidate: Option<Preset>,
    apply_revision: Option<u32>,
    apply_enabled: bool,
    restore_read: bool,
    pub(super) name: [u8; 32],
    name_op: usize,
    name_return: (Screen, usize),
    pub(super) error: &'static [u8],
    pub(super) error_line: u16,
    pub(super) storage: Option<StorageRequest>,
    inflight: bool,
    pub(super) preference_failed: bool,
    token: u32,
    pub(super) idle: u16,
    pub(super) hint: u16,
    pub(super) reason_ms: u16,
    hint_shown: bool,
    direction: i32,
    streak: u8,
}

impl Default for Equalizer {
    fn default() -> Self {
        Self {
            available: false,
            screen: Screen::Overview,
            focus: 1,
            overview: 1,
            inspector: 0,
            selector: Screen::Bands,
            source: Source::BuiltIn,
            last_source: None,
            rows: Rows::default(),
            anchor: None,
            slot: 0,
            field: Field::Hz,
            value: 0,
            initial: 0,
            live_preview: false,
            previewing: false,
            range: 0,
            band_only: false,
            saved: Profile::FLAT,
            draft: Profile::FLAT,
            active: built_in_row(0),
            original: None,
            enabled: false,
            dry: false,
            compare_start: false,
            policy: Policy::Manual,
            prior_policy: Policy::Manual,
            engine: EngineState::default(),
            engine_revision: 0,
            engine_pending: None,
            curve_revision: 1,
            curve_sent: 0,
            curve_age: 100,
            curve: None,
            centers: [0; 10],
            confirmation: Action::Exit,
            return_screen: Screen::Overview,
            return_focus: 1,
            candidate: None,
            apply_revision: None,
            apply_enabled: false,
            restore_read: false,
            name: [0; 32],
            name_op: 0,
            name_return: (Screen::Overview, 1),
            error: b"",
            error_line: 0,
            storage: None,
            inflight: false,
            preference_failed: false,
            token: 0,
            idle: 0,
            hint: 0,
            reason_ms: 0,
            hint_shown: false,
            direction: 0,
            streak: 0,
        }
    }
}

fn built_in_row(index: usize) -> Row {
    let mut name = [0; 32];
    let label = NAMES[index].as_bytes();
    name[..label.len()].copy_from_slice(label);
    Row {
        id: Id::BuiltIn(index as u8),
        name,
        volume: [0; 4],
        valid: true,
    }
}

impl Equalizer {
    /// Install the validated startup selection and expose Equalizer in Settings.
    /// Preserve a missing source's identity with processing off until recovery.
    pub fn restore(&mut self, row: Option<Preset>, enabled: bool, policy: Policy) {
        self.available = true;
        if let Some(preset) = row {
            self.active = preset.row;
            self.saved = preset.profile;
            self.draft = self.saved;
            self.original = preset.original;
            self.last_source = Some(match self.active.id {
                Id::BuiltIn(_) => Source::BuiltIn,
                Id::Imported(_) => Source::Imported,
                Id::User(_) => Source::User,
            });
        }
        self.enabled = enabled && self.active.valid;
        self.policy = policy;
        self.prior_policy = policy;
        self.request(false, None);
        self.invalidate_curve(true);
    }

    pub(super) fn enter(&mut self) {
        self.go(Screen::Overview, 1);
        if !self.hint_shown {
            self.hint = 1_500;
            self.hint_shown = true;
        }
    }

    pub(super) fn tick(&mut self, elapsed: u32) {
        let elapsed = elapsed.min(u16::MAX as u32) as u16;
        self.idle = self.idle.saturating_add(elapsed);
        self.curve_age = self.curve_age.saturating_add(elapsed);
        self.hint = self.hint.saturating_sub(elapsed);
        self.reason_ms = self.reason_ms.saturating_sub(elapsed);
    }

    pub(super) fn next_change_ms(&self) -> u32 {
        let mut next = u32::MAX;
        for remaining in [self.hint, self.reason_ms] {
            if remaining != 0 {
                next = next.min(u32::from(remaining));
            }
        }
        if self.busy() && self.idle < 150 {
            next = next.min(u32::from(150 - self.idle));
        }
        if self.screen == Screen::Presets
            && self.row_at(self.focus).is_some_and(|row| row.name[18] != 0)
            && self.idle != u16::MAX
        {
            next = next.min(u32::from(100 - self.idle % 100));
        }
        next
    }

    pub(super) fn busy(&self) -> bool {
        self.storage.is_some()
            || self.apply_revision.is_some()
            || self.screen == Screen::Presets && self.rows.scanning
    }

    pub(super) fn dirty(&self) -> bool {
        self.saved != self.draft || self.policy != self.prior_policy
    }

    fn request(&mut self, allow_increase: bool, preference: Option<Id>) {
        self.engine_revision = self.engine_revision.wrapping_add(1);
        self.engine_pending = Some(EngineRequest {
            revision: self.engine_revision,
            profile: self.draft,
            enabled: self.enabled,
            dry: self.dry,
            policy: self.policy,
            allow_increase,
            preference,
        });
    }

    /// Enable field audition once the board can retain trim across previews.
    pub fn set_live_preview(&mut self, enabled: bool) {
        self.live_preview = enabled;
        if !enabled {
            self.cancel_preview();
        }
    }

    pub fn take_engine_request(&mut self) -> Option<EngineRequest> {
        self.engine_pending.take()
    }

    /// Publish block-boundary status. Reports from superseded UI requests are ignored.
    pub fn set_engine(&mut self, state: EngineState) -> bool {
        if state.revision != self.engine_revision || state == self.engine {
            return false;
        }
        if state.rate != self.engine.rate {
            self.curve = None;
            self.invalidate_curve(true);
        }
        if state.signal == SignalState::Skip && self.engine.signal != SignalState::Skip {
            self.reason_ms = 1_200;
        }
        self.engine = state;
        if self.apply_revision == Some(state.revision) {
            self.apply_revision = None;
            if state.signal == SignalState::Error {
                self.candidate = None;
                self.request(false, None);
            } else if let Some(preset) = self.candidate.take() {
                self.enabled = self.apply_enabled;
                self.dry = false;
                self.load(preset);
                self.last_source = Some(self.source);
            }
        }
        true
    }

    fn load(&mut self, preset: Preset) {
        self.active = preset.row;
        self.saved = preset.profile;
        self.draft = self.saved;
        self.original = preset.original;
        self.prior_policy = self.policy;
        self.invalidate_curve(true);
    }

    fn invalidate_curve(&mut self, settled: bool) {
        self.curve_revision = self.curve_revision.wrapping_add(1);
        if settled {
            self.curve_age = 100;
        }
    }

    fn visible_curve(&self) -> bool {
        matches!(
            self.screen,
            Screen::Overview | Screen::Graph | Screen::Curve
        )
    }

    /// Columns 2 through 125, uniform log-frequency from 20 Hz to 20 kHz.
    /// The response uses tenths of a dB before preamp. Supply marker columns
    /// computed with the same logarithmic mapping, clamped to the plot.
    pub fn take_curve_request(&mut self) -> Option<CurveRequest> {
        if self.curve_sent == self.curve_revision || self.curve_age < 100 || !self.visible_curve() {
            return None;
        }
        self.curve_sent = self.curve_revision;
        self.curve_age = 0;
        Some(CurveRequest {
            revision: self.curve_sent,
            profile: self.draft,
            rate: self.engine.rate,
            band_only: (self.screen == Screen::Curve && self.band_only).then_some(self.slot as u8),
        })
    }

    pub fn set_curve(&mut self, revision: u32, response: [i16; 124], centers: [u8; 10]) -> bool {
        if revision != self.curve_sent || revision != self.curve_revision {
            return false;
        }
        self.curve = Some(response);
        self.centers = centers;
        true
    }

    pub fn list_request(&self) -> Option<ListRequest> {
        (self.screen == Screen::Presets && self.source != Source::BuiltIn).then_some(ListRequest {
            source: self.source,
            index: self.focus as u16,
            anchor: self.anchor,
        })
    }

    /// Resolve the anchor to its current index when publishing a refreshed list.
    pub fn set_rows(&mut self, request: ListRequest, rows: Rows) -> bool {
        if self.list_request() != Some(request) {
            return false;
        }
        let changed = self.rows != rows;
        self.rows = rows;
        self.focus = usize::from(rows.index.min(rows.count));
        self.anchor = self.row_at(self.focus).map(|row| row.id);
        changed
    }

    pub fn take_storage_request(&mut self) -> Option<StorageRequest> {
        if self.inflight || self.storage.is_none() || self.screen == Screen::Error {
            return None;
        }
        self.inflight = true;
        self.storage
    }

    /// The board uses the token to discard a read canceled while it waited for storage.
    pub fn storage_pending(&self, token: u32) -> bool {
        self.inflight && self.storage.is_some_and(|request| request.token == token)
    }

    pub fn write_pending(&self) -> bool {
        self.storage.is_some_and(|request| {
            matches!(
                request.op,
                StorageOp::Save { .. } | StorageOp::Rename { .. } | StorageOp::Delete(_)
            )
        })
    }

    pub fn set_preference_failed(&mut self, failed: bool) -> bool {
        core::mem::replace(&mut self.preference_failed, failed) != failed
    }

    fn store(&mut self, op: StorageOp) {
        self.token = self.token.wrapping_add(1);
        self.storage = Some(StorageRequest {
            token: self.token,
            op,
        });
    }

    pub fn storage_result(&mut self, token: u32, result: StorageResult) -> bool {
        let Some(request) = self
            .storage
            .filter(|req| self.inflight && req.token == token)
        else {
            return false;
        };
        self.inflight = false;
        if let StorageResult::Error { reason, line } = result {
            self.remember();
            self.error = reason;
            self.error_line = line;
            self.go(Screen::Error, 0);
            return true;
        }
        self.storage = None;
        if let StorageResult::Preset(preset) = result {
            match request.op {
                StorageOp::Read(_) if self.restore_read => {
                    self.restore_read = false;
                    self.draft = preset.profile;
                    self.changed(true);
                }
                StorageOp::Read(_) => self.propose(preset),
                StorageOp::Save { .. } => {
                    self.load(preset);
                    self.request(false, Some(self.active.id));
                    self.go(Screen::Overview, self.overview);
                }
                StorageOp::Rename { id, .. } if id == self.active.id => {
                    self.active = preset.row;
                    self.go(Screen::Manage, self.name_op);
                }
                _ => (),
            }
        } else if let StorageOp::Delete(id) = request.op
            && id == self.active.id
        {
            self.active.valid = false;
            self.original = None;
        }
        true
    }

    pub(super) fn row_at(&self, index: usize) -> Option<Row> {
        if self.source == Source::BuiltIn {
            return (index < NAMES.len()).then(|| built_in_row(index));
        }
        if index == 0 {
            return None;
        }
        let slot = index.checked_sub(self.rows.first as usize)?;
        self.rows.rows.get(slot).copied().flatten()
    }

    fn propose(&mut self, preset: Preset) {
        self.candidate = Some(preset);
        self.prompt(Action::Apply);
    }

    fn apply(&mut self, enable: bool, safe: bool) {
        let Some(mut preset) = self.candidate else {
            return;
        };
        if !preset.row.valid
            || !preset.profile.valid(if self.engine.rate == 0 {
                48_000
            } else {
                self.engine.rate
            })
        {
            return;
        }
        if preset.missing_preamp || safe {
            preset.profile.preamp = preset.profile.preamp.min(if safe { -240 } else { 0 });
        }
        self.apply_enabled = self.enabled || enable;
        self.request(false, Some(preset.row.id));
        if let Some(request) = &mut self.engine_pending {
            request.profile = preset.profile;
            request.enabled = self.apply_enabled;
            request.dry = false;
        }
        self.candidate = Some(preset);
        self.apply_revision = Some(self.engine_revision);
        self.restore_screen();
    }

    fn changed(&mut self, settled: bool) {
        self.previewing = false;
        self.invalidate_curve(settled);
        if !self.dry {
            self.request(false, None);
        }
    }

    fn cancel_preview(&mut self) {
        if core::mem::take(&mut self.previewing) {
            self.request(false, None);
        }
    }

    fn audition(&mut self, dry: bool) {
        if self.enabled && dry != self.dry {
            self.dry = dry;
            self.previewing = false;
            self.request(false, None);
        }
    }

    fn go(&mut self, screen: Screen, focus: usize) {
        if (screen == Screen::Curve || self.screen == Screen::Curve) && self.screen != screen {
            self.invalidate_curve(true);
        }
        self.screen = screen;
        self.focus = focus;
    }

    fn remember(&mut self) {
        self.return_screen = self.screen;
        self.return_focus = self.focus;
    }

    fn restore_screen(&mut self) {
        self.go(self.return_screen, self.return_focus);
    }

    fn prompt(&mut self, action: Action) {
        self.remember();
        self.confirmation = action;
        self.go(Screen::Prompt, 0);
    }

    fn end(&mut self) -> bool {
        self.audition(false);
        true
    }

    fn discard(&mut self) {
        self.draft = self.saved;
        self.policy = self.prior_policy;
        self.changed(true);
    }

    fn source_list(&mut self, source: Source) {
        self.source = source;
        self.anchor = match (source, self.active.id) {
            (Source::Imported, id @ Id::Imported(_)) | (Source::User, id @ Id::User(_)) => Some(id),
            _ => None,
        };
        self.rows = Rows::default();
        let index = match (source, self.active.id) {
            (Source::BuiltIn, Id::BuiltIn(index)) => index as usize,
            _ => 0,
        };
        self.go(Screen::Presets, index);
    }

    fn number(&mut self, field: Field) {
        let band = self.draft.bands[self.slot];
        self.field = field;
        self.initial = match field {
            Field::Hz => i32::from(band.hz),
            Field::Gain => i32::from(band.gain),
            Field::Q => i32::from(band.q),
            Field::Kind => match band.kind {
                Kind::Peak => 0,
                Kind::LowShelf => 1,
                Kind::HighShelf => 2,
            },
            Field::Preamp => i32::from(self.draft.preamp),
        };
        self.value = self.initial;
        self.direction = 0;
        self.streak = 0;
        self.go(Screen::Number, 0);
    }

    pub(super) fn prompt_choices(&self) -> &'static [&'static [u8]] {
        match self.confirmation {
            Action::Exit => &[b"KEEP EDITING", b"DISCARD"],
            Action::Apply if self.dirty() => &[b"KEEP EDITING", b"DISCARD THEN APPLY", b"DETAILS"],
            Action::Apply if self.candidate.is_some_and(|p| !p.row.valid) => {
                &[b"CANCEL", b"DETAILS"]
            }
            Action::Apply if self.candidate.is_some_and(|p| p.missing_preamp) => {
                &[b"CANCEL", b"USE 0 DB", b"USE -24 DB", b"DETAILS"]
            }
            Action::Apply if !self.enabled => &[
                b"CANCEL",
                b"ENABLE + APPLY",
                b"APPLY OFF",
                b"DETAILS",
                b"SAFE + ENABLE",
            ],
            Action::Apply => &[b"CANCEL", b"APPLY", b"SAFE PREAMP", b"DETAILS"],
            Action::Toggle if self.enabled => &[b"CANCEL", b"DISABLE"],
            Action::Toggle => &[b"CANCEL", b"ENABLE"],
            Action::Reset => &[b"CANCEL", b"RESET BAND"],
            Action::Delete => &[b"CANCEL", b"DELETE"],
            Action::Restore => &[b"CANCEL", b"RESTORE"],
            Action::New => &[b"KEEP EDITING", b"DISCARD"],
            Action::Trim => &[b"CANCEL", b"ALLOW INCREASE"],
        }
    }

    fn confirm(&mut self) -> bool {
        let choice = self.focus;
        if choice == 0 {
            self.restore_screen();
            return false;
        }
        match self.confirmation {
            Action::Exit => {
                self.discard();
                return self.end();
            }
            Action::Apply if self.prompt_choices()[choice] == b"DETAILS" => {
                self.go(Screen::Details, 0);
            }
            Action::Apply if self.dirty() => {
                self.discard();
                self.focus = 0;
            }
            Action::Apply => {
                let missing = self.candidate.is_some_and(|p| p.missing_preamp);
                let enable = !self.enabled && (choice == 1 || choice == 4 || missing);
                self.apply(
                    enable,
                    (choice == 2 && (missing || self.enabled)) || choice == 4,
                );
            }
            Action::Toggle => {
                self.enabled = !self.enabled;
                self.dry = false;
                self.request(false, Some(self.active.id));
                self.restore_screen();
            }
            Action::Reset => {
                self.draft.bands[self.slot] = self.saved.bands[self.slot];
                self.changed(true);
                self.restore_screen();
            }
            Action::Delete => {
                self.store(StorageOp::Delete(self.active.id));
                self.restore_screen();
            }
            Action::Restore => {
                if let Some(id) = self.original {
                    self.restore_read = true;
                    self.store(StorageOp::Read(id));
                } else {
                    self.discard();
                }
                self.restore_screen();
            }
            Action::New => {
                self.restore_screen();
                self.new_draft();
            }
            Action::Trim => {
                self.draft.preamp = self.value as i16;
                self.policy = Policy::Manual;
                self.request(true, None);
                self.go(Screen::Preamp, 2);
            }
        }
        false
    }

    fn set_numeric(&mut self) -> bool {
        let value = self.value;
        if self.initial == value {
            return true;
        }
        if self.field == Field::Preamp {
            if self.enabled && (value > i32::from(self.engine.trim) || self.policy == Policy::Auto)
            {
                self.prompt(Action::Trim);
                return false;
            }
            self.draft.preamp = value as i16;
            self.policy = Policy::Manual;
            return true;
        }
        Self::update_band(&mut self.draft, self.slot, self.field, value);
        true
    }

    fn update_band(profile: &mut Profile, slot: usize, field: Field, value: i32) {
        let band = &mut profile.bands[slot];
        match field {
            Field::Hz => band.hz = value as u16,
            Field::Gain => band.gain = value as i16,
            Field::Q => band.q = value as u16,
            Field::Kind => {
                band.kind = [Kind::Peak, Kind::LowShelf, Kind::HighShelf][value as usize]
            }
            Field::Preamp => profile.preamp = value as i16,
        }
    }

    fn preview(&mut self) {
        if !self.live_preview || self.dry || self.engine.rate == 0 || !self.enabled {
            return;
        }
        if self.field == Field::Preamp
            && (self.value > i32::from(self.engine.trim) || self.policy == Policy::Auto)
        {
            self.cancel_preview();
            return;
        }
        let mut profile = self.draft;
        Self::update_band(&mut profile, self.slot, self.field, self.value);
        if !profile.valid(self.engine.rate) {
            self.cancel_preview();
            return;
        }
        self.request(false, None);
        if let Some(request) = &mut self.engine_pending {
            request.profile = profile;
        }
        self.previewing = true;
    }

    fn rotate_number(&mut self, detents: i32, gap: u16) {
        let previous = self.value;
        let direction = detents.signum();
        if direction != self.direction || gap >= 250 {
            self.streak = 0;
        } else {
            self.streak = self.streak.saturating_add(1);
        }
        self.direction = direction;
        let speed = if gap < 55 && self.streak >= 2 {
            2
        } else {
            usize::from(gap < 140 && self.streak > 0)
        };
        let (min, max, step) = match self.field {
            Field::Hz => (20, 20_000, 1),
            Field::Gain => (-120, 120, [1, 5, 10][speed]),
            Field::Q => (10, 1000, [1, 5, 25][speed]),
            Field::Kind => (0, 2, 1),
            Field::Preamp => (-240, 120, [1, 5, 10][speed]),
        };
        let delta = detents.clamp(-32, 32);
        if self.field == Field::Hz && speed != 0 {
            // Q16 multipliers for ±1/24 and ±1/6 octave.
            let ratio = match (speed, direction) {
                (1, 1) => 67456,
                (2, 1) => 73562,
                (1, _) => 63670,
                _ => 58386,
            };
            for _ in 0..delta.unsigned_abs() {
                let next = (self.value * ratio + 32_768) >> 16;
                self.value = if next == self.value {
                    next + direction
                } else {
                    next
                }
                .clamp(min, max);
            }
        } else {
            let next = (self.value + delta * step).clamp(min, max);
            self.value = if self.field == Field::Gain && self.value * next < 0 {
                0
            } else {
                next
            };
        }
        if self.value != previous {
            self.preview();
        }
    }

    fn new_draft(&mut self) {
        self.name_op = 3;
        self.open_name();
    }

    fn open_name(&mut self) {
        self.name_return = (self.screen, self.focus);
        self.name = if self.name_op == 2 {
            self.active.name
        } else {
            [0; 32]
        };
        self.go(Screen::Name, CHARS.len());
    }

    fn name_done(&mut self) {
        if self.name_op == 2 {
            if self.name[0] != 0 {
                self.store(StorageOp::Rename {
                    id: self.active.id,
                    name: self.name,
                });
            }
        } else if self.name_op == 3 {
            self.store(StorageOp::Save {
                id: None,
                original: None,
                name: self.name,
                profile: Profile::FLAT,
            });
        } else {
            // Empty names request the next unused "User NN" from storage.
            self.save(None, self.name);
        }
    }

    fn save(&mut self, id: Option<Id>, name: [u8; 32]) {
        let original = match self.active.id {
            Id::User(_) => self.original,
            id => Some(id),
        };
        self.store(StorageOp::Save {
            id,
            original,
            name,
            profile: self.draft,
        });
    }

    fn overview_select(&mut self) {
        self.overview = self.focus;
        match self.focus {
            0 if self.enabled || self.active.valid => self.prompt(Action::Toggle),
            1 => match self.last_source {
                Some(source) => self.source_list(source),
                None => self.go(Screen::Sources, 0),
            },
            2 => self.go(Screen::Bands, self.slot),
            3 => self.go(Screen::Preamp, 0),
            4 => self.go(Screen::Graph, self.slot),
            5 => {
                if let Id::User(_) = self.active.id
                    && self.active.valid
                {
                    self.save(Some(self.active.id), self.active.name);
                } else {
                    self.name_op = 0;
                    self.open_name();
                }
            }
            6 => self.go(Screen::Manage, 0),
            7 => {
                self.compare_start = self.dry;
                self.go(Screen::Compare, usize::from(!self.dry));
            }
            8 if matches!(self.engine.signal, SignalState::Skip | SignalState::Error) => {
                self.remember();
                self.error = self.engine.reason;
                self.error_line = 0;
                self.go(Screen::Error, 0);
            }
            8 => self.go(Screen::Preamp, 0),
            _ => (),
        }
    }

    fn select(&mut self) -> bool {
        match self.screen {
            Screen::Overview => self.overview_select(),
            Screen::Sources => {
                self.source_list([Source::BuiltIn, Source::Imported, Source::User][self.focus])
            }
            Screen::Presets => match self.row_at(self.focus) {
                Some(Row {
                    id: Id::BuiltIn(index),
                    ..
                }) => self.propose(Preset {
                    row: built_in_row(index as usize),
                    profile: builtin(index as usize),
                    original: None,
                    missing_preamp: false,
                    filters: 10,
                    path: [0; 64],
                }),
                Some(row) => self.store(StorageOp::Read(row.id)),
                None if self.source == Source::Imported && self.focus == 0 => {
                    self.store(StorageOp::Rescan)
                }
                None if self.source == Source::User && self.focus == 0 => {
                    if self.dirty() {
                        self.prompt(Action::New);
                    } else {
                        self.new_draft();
                    }
                }
                _ => (),
            },
            Screen::Bands | Screen::Graph => {
                if self.focus == 10 {
                    self.range = (self.range + 1) % 3;
                } else {
                    self.slot = self.focus;
                    self.selector = self.screen;
                    self.go(Screen::Inspector, 0);
                }
            }
            Screen::Inspector => {
                self.inspector = self.focus;
                match self.focus {
                    0..=3 => {
                        self.number([Field::Hz, Field::Gain, Field::Q, Field::Kind][self.focus])
                    }
                    4 => {
                        self.draft.bands[self.slot].enabled ^= true;
                        self.changed(true);
                    }
                    5 => {
                        self.band_only = false;
                        self.go(Screen::Curve, 0);
                    }
                    6 => self.prompt(Action::Reset),
                    _ => self.go(self.selector, self.slot),
                }
            }
            Screen::Number => {
                if self.set_numeric() {
                    self.changed(true);
                    self.finish_field();
                }
            }
            Screen::Curve => self.go(Screen::Inspector, self.inspector),
            Screen::Preamp => {
                if self.focus == 2 {
                    self.number(Field::Preamp);
                } else if let Some(required @ 0..=240) = self.engine.required {
                    self.draft.preamp = self
                        .draft
                        .preamp
                        .min(self.engine.trim)
                        .min(-(required as i16));
                    self.policy = [Policy::Auto, Policy::Once][self.focus];
                    self.changed(true);
                }
            }
            Screen::Compare => {
                self.audition(self.compare_start);
                self.go(Screen::Overview, self.overview);
            }
            Screen::Manage => match self.focus {
                0 | 1 => {
                    self.name_op = self.focus;
                    self.open_name();
                }
                2 if self.active.valid && matches!(self.active.id, Id::User(_)) => {
                    self.name_op = 2;
                    self.open_name();
                }
                3 => self.prompt(Action::Restore),
                4 if !self.enabled
                    && self.engine.signal == SignalState::Off
                    && matches!(self.active.id, Id::User(_))
                    && self.active.valid =>
                {
                    self.prompt(Action::Delete);
                }
                _ => (),
            },
            Screen::Name if self.focus == CHARS.len() => self.name_done(),
            Screen::Name => {
                if let Some(byte) = self.name.iter_mut().find(|byte| **byte == 0) {
                    *byte = CHARS[self.focus];
                }
            }
            Screen::Details => self.go(Screen::Prompt, 0),
            Screen::Prompt => return self.confirm(),
            Screen::Error => {
                if self.storage.is_some() && self.focus == 0 {
                    self.token = self.token.wrapping_add(1);
                    if let Some(req) = &mut self.storage {
                        req.token = self.token;
                    }
                } else {
                    self.storage = None;
                    self.restore_read = false;
                }
                self.restore_screen();
            }
        }
        false
    }

    fn finish_field(&mut self) {
        if self.field == Field::Preamp {
            self.go(Screen::Preamp, 2);
        } else {
            self.go(Screen::Inspector, self.inspector);
        }
    }

    fn back(&mut self) -> bool {
        match self.screen {
            Screen::Overview if self.dirty() => self.prompt(Action::Exit),
            Screen::Overview => return self.end(),
            Screen::Presets => self.go(Screen::Sources, self.source as usize),
            Screen::Sources | Screen::Bands | Screen::Graph | Screen::Preamp | Screen::Manage => {
                self.go(Screen::Overview, self.overview);
            }
            Screen::Compare => {
                self.audition(self.compare_start);
                self.go(Screen::Overview, self.overview);
            }
            Screen::Inspector => self.go(self.selector, self.slot),
            Screen::Curve => self.go(Screen::Inspector, self.inspector),
            Screen::Number => {
                self.cancel_preview();
                self.finish_field();
            }
            Screen::Details => self.go(Screen::Prompt, 0),
            Screen::Prompt => self.restore_screen(),
            Screen::Error => {
                self.storage = None;
                self.restore_read = false;
                self.restore_screen();
            }
            Screen::Name => self.go(self.name_return.0, self.name_return.1),
        }
        false
    }

    fn rotate(&mut self, detents: i32, gap: u16) {
        let len = match self.screen {
            Screen::Overview => {
                let show_status = self.warning().is_some() || self.focus == 8;
                8 + usize::from(show_status)
            }
            Screen::Sources => SOURCES.len(),
            Screen::Presets if self.source == Source::BuiltIn => NAMES.len(),
            Screen::Presets => usize::from(self.rows.count) + 1,
            Screen::Bands => 10,
            Screen::Graph => 11,
            Screen::Inspector => FIELDS.len(),
            Screen::Preamp => HEADROOM.len(),
            Screen::Compare | Screen::Curve => 2,
            Screen::Manage => MANAGE.len(),
            Screen::Name => CHARS.len() + 1,
            Screen::Prompt => self.prompt_choices().len(),
            Screen::Error => 1 + usize::from(self.storage.is_some()),
            Screen::Details => 4,
            Screen::Number => return self.rotate_number(detents, gap),
        };
        let prior = self.focus;
        let detents =
            if self.screen == Screen::Presets && gap < 55 && detents.signum() == self.direction {
                detents.saturating_mul(3)
            } else {
                detents
            };
        self.direction = detents.signum();
        self.focus = offset_index(self.focus, detents, len);
        if self.focus == prior {
            return;
        }
        match self.screen {
            Screen::Presets => self.anchor = None,
            Screen::Bands | Screen::Graph if self.focus < 10 => self.slot = self.focus,
            Screen::Compare => self.audition(self.focus == 0),
            Screen::Curve => {
                self.band_only = self.focus == 1;
                self.invalidate_curve(true);
            }
            _ => (),
        }
    }

    pub(super) fn warning(&self) -> Option<&'static [u8]> {
        match self.engine.signal {
            SignalState::Skip | SignalState::Error => Some(b"WHY"),
            SignalState::On if self.engine.clip || self.engine.risk => Some(b"FIX"),
            _ => None,
        }
    }

    pub(super) fn input(&mut self, event: Event) -> bool {
        if self.storage.is_some() && self.screen != Screen::Error || self.apply_revision.is_some() {
            if event == Event::Back && self.storage.is_some() {
                self.storage = None;
                self.inflight = false;
                self.restore_read = false;
            }
            return false;
        }
        let gap = self.idle;
        self.idle = 0;
        match event {
            Event::Back => return self.back(),
            Event::Select => return self.select(),
            Event::Rotate(detents) if detents != 0 => self.rotate(detents, gap),
            Event::Previous | Event::Next if self.screen == Screen::Name => {
                if event == Event::Previous {
                    if let Some(byte) = self.name.iter_mut().rfind(|byte| **byte != 0) {
                        *byte = 0;
                    }
                } else {
                    self.name_done();
                }
            }
            Event::Previous | Event::Next
                if matches!(
                    self.screen,
                    Screen::Overview
                        | Screen::Graph
                        | Screen::Bands
                        | Screen::Inspector
                        | Screen::Number
                        | Screen::Curve
                        | Screen::Compare
                ) =>
            {
                self.audition(event == Event::Previous)
            }
            _ => (),
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{Framebuffer, Ui};

    #[test]
    fn back_cancels_a_waiting_read_and_ignores_its_late_result() {
        let mut eq = Equalizer::default();
        eq.enter();
        eq.store(StorageOp::Read(Id::Imported(8)));
        let read = eq.take_storage_request().unwrap();
        assert!(eq.storage_pending(read.token));

        assert!(!eq.input(Event::Back));
        assert!(!eq.storage_pending(read.token));
        assert!(!eq.storage_result(read.token, StorageResult::Done));
        assert!(!eq.busy());
    }

    #[test]
    fn failed_or_canceled_save_retains_the_draft() {
        let mut eq = Equalizer::default();
        eq.enter();
        eq.draft.preamp = -37;
        eq.store(StorageOp::Save {
            id: None,
            original: None,
            name: [0; 32],
            profile: eq.draft,
        });
        let first = eq.take_storage_request().unwrap();
        assert!(eq.write_pending());
        assert!(eq.storage_result(
            first.token,
            StorageResult::Error {
                reason: b"STOP AND RETRY SAVE",
                line: 0,
            }
        ));
        eq.input(Event::Select);
        let retry = eq.take_storage_request().unwrap();
        assert_ne!(retry.token, first.token);
        assert_eq!(retry.op, first.op);
        assert!(!eq.input(Event::Back));
        assert!(!eq.write_pending());
        assert!(!eq.storage_result(retry.token, StorageResult::Done));
        assert_eq!(eq.draft.preamp, -37);
        assert!(eq.dirty());
    }

    #[test]
    fn nano_equalizer_returns_to_its_settings_card_after_clean_and_dirty_exit() {
        use super::super::{EQUALIZER_SETTING, Page};

        let mut ui = Ui::nano();
        ui.enable_music();
        ui.equalizer().restore(None, false, Policy::Manual);
        let preferences = ui.settings_bytes();
        ui.input(Event::Rotate(i32::MAX));
        ui.input(Event::Select);
        ui.input(Event::Rotate(EQUALIZER_SETTING as i32));
        assert_eq!((ui.page, ui.setting), (Page::Settings, EQUALIZER_SETTING));
        let mut settings = Framebuffer::default();
        ui.render(&mut settings);

        ui.input(Event::WheelClick);
        assert!(ui.equalizer_open());
        assert!(ui.music_playback_open());
        let mut equalizer = Framebuffer::default();
        ui.render(&mut equalizer);
        assert!(equalizer.pixel(0, 25));
        ui.input(Event::WheelHold);
        assert_eq!((ui.page, ui.setting), (Page::Settings, EQUALIZER_SETTING));

        ui.input(Event::WheelClick);
        ui.peq.draft.preamp = -37;
        ui.input(Event::WheelHold);
        assert_eq!(ui.peq.screen, Screen::Prompt);
        ui.input(Event::WheelClick);
        assert!(ui.equalizer_open());
        assert!(ui.peq.dirty());
        ui.input(Event::WheelHold);
        ui.input(Event::Rotate(1));
        ui.input(Event::WheelClick);
        assert_eq!((ui.page, ui.setting), (Page::Settings, EQUALIZER_SETTING));
        assert!(!ui.peq.dirty());
        assert_eq!(ui.settings_bytes(), preferences);
        assert!(!ui.take_rebuild_library());
        let mut returned = Framebuffer::default();
        ui.render(&mut returned);
        assert_eq!(returned, settings);
    }

    #[test]
    fn selection_is_silent_until_confirmed_and_remembered_after_ack() {
        let mut eq = Equalizer::default();
        eq.enter();
        eq.input(Event::Select);
        eq.input(Event::Select);
        eq.input(Event::Rotate(1));
        eq.input(Event::Select);
        assert_eq!(eq.focus, 0);
        assert!(eq.take_engine_request().is_none());
        eq.input(Event::Rotate(1));
        eq.input(Event::Select);
        let request = eq.take_engine_request().unwrap();
        assert!(request.enabled);
        assert!(!request.allow_increase);
        assert_eq!(eq.active.id, Id::BuiltIn(0));
        assert!(!eq.set_engine(EngineState {
            revision: request.revision - 1,
            ..EngineState::default()
        }));
        assert!(eq.set_engine(EngineState {
            revision: request.revision,
            signal: SignalState::On,
            ..EngineState::default()
        }));
        assert_eq!(eq.active.id, Id::BuiltIn(1));
        eq.enter();
        eq.input(Event::Select);
        assert_eq!((eq.screen, eq.focus), (Screen::Presets, 1));
    }

    #[test]
    fn preview_cancellation_and_dry_edits_keep_preferences_out_of_audio_requests() {
        let mut eq = Equalizer {
            enabled: true,
            ..Equalizer::default()
        };
        eq.engine.rate = 48_000;
        eq.set_live_preview(true);
        eq.number(Field::Gain);
        eq.input(Event::Rotate(1));
        let preview = eq.take_engine_request().unwrap();
        assert_eq!(preview.profile.bands[0].gain, 1);
        assert_eq!(preview.preference, None);
        eq.input(Event::Back);
        assert_eq!(eq.take_engine_request().unwrap().profile, Profile::FLAT);
        eq.input(Event::Previous);
        let dry = eq.take_engine_request().unwrap();
        assert!(dry.dry);
        eq.number(Field::Gain);
        eq.input(Event::Rotate(1));
        eq.input(Event::Select);
        assert!(eq.take_engine_request().is_none());
        eq.input(Event::Next);
        assert_eq!(eq.take_engine_request().unwrap().profile.bands[0].gain, 1);
    }

    #[test]
    fn preamp_increase_and_dirty_exit_default_to_cancel() {
        let mut eq = Equalizer {
            enabled: true,
            ..Equalizer::default()
        };
        eq.number(Field::Preamp);
        eq.input(Event::Rotate(1));
        eq.input(Event::Select);
        assert_eq!(eq.screen, Screen::Prompt);
        eq.input(Event::Select);
        assert!(eq.take_engine_request().is_none());
        eq.input(Event::Select);
        eq.input(Event::Rotate(1));
        eq.input(Event::Select);
        assert!(eq.take_engine_request().unwrap().allow_increase);
        eq.input(Event::Back);
        eq.input(Event::Back);
        assert_eq!((eq.screen, eq.focus), (Screen::Prompt, 0));
        assert!(!eq.input(Event::Select));
        assert!(eq.dirty());
    }

    #[test]
    fn stable_rows_and_stale_storage_results_preserve_focus_and_draft() {
        let mut eq = Equalizer::default();
        eq.source_list(Source::User);
        let query = eq.list_request().unwrap();
        let row = Row {
            id: Id::User(10),
            ..built_in_row(1)
        };
        eq.set_rows(
            query,
            Rows {
                index: 1,
                first: 1,
                count: 2,
                rows: [Some(row), None, None],
                ..Rows::default()
            },
        );
        let query = eq.list_request().unwrap();
        assert_eq!(query.anchor, Some(row.id));
        eq.set_rows(
            query,
            Rows {
                index: 2,
                first: 1,
                count: 2,
                rows: [None, Some(row), None],
                ..Rows::default()
            },
        );
        assert_eq!(eq.row_at(eq.focus), Some(row));
        eq.store(StorageOp::Read(row.id));
        let request = eq.take_storage_request().unwrap();
        eq.draft.preamp = -10;
        let failed = StorageResult::Error {
            reason: b"FULL",
            line: 0,
        };
        assert!(!eq.storage_result(request.token + 1, failed));
        assert!(eq.storage_result(request.token, failed));
        eq.input(Event::Select);
        assert_ne!(eq.take_storage_request().unwrap().token, request.token);
        assert_eq!(eq.draft.preamp, -10);
    }

    #[test]
    fn graph_rejects_superseded_samples_and_uses_one_slot_selection() {
        let mut eq = Equalizer::default();
        let first = eq.take_curve_request().unwrap();
        eq.invalidate_curve(false);
        assert!(!eq.set_curve(first.revision, [0; 124], [125; 10]));
        assert!(eq.take_curve_request().is_none());
        eq.tick(100);
        let second = eq.take_curve_request().unwrap();
        assert!(eq.set_curve(second.revision, [0; 124], [2; 10]));
        eq.go(Screen::Graph, 0);
        eq.input(Event::Rotate(9));
        eq.input(Event::Select);
        eq.input(Event::Rotate(5));
        eq.input(Event::Select);
        eq.input(Event::Rotate(1));
        assert_eq!(eq.take_curve_request().unwrap().band_only, Some(9));
    }
}
