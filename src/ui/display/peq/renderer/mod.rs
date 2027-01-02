//! EQ display formatting and drawing shared by the player and isolated module.

mod paint;
mod small_font;

use super::{
    Action, CHARS, FIELDS, Field, HEADROOM, MANAGE, OVERVIEW, SOURCES, Screen, SignalState, Source,
    decimal, trimmed,
};
use crate::peq::{Band, Kind, NAMES};
use crate::ui::peq::{Id, Row};
use paint::{Canvas, measure, pitch};

/// Immutable, build-paired display input. The renderer retains no references
/// to the snapshot, framebuffer or service callback.
#[repr(C)]
pub struct EqSnapshot {
    pub(super) body: Body,
    pub(super) screen: Screen,
    pub(super) source: Source,
    pub(super) focus: u16,
    pub(super) idle: u16,
    pub(super) signal: SignalState,
    pub(super) clip: bool,
    pub(super) risk: bool,
    pub(super) dirty: bool,
    pub(super) busy: bool,
    pub(super) saving: bool,
    pub(super) enabled: bool,
}

const _: () = assert!(core::mem::size_of::<EqSnapshot>() <= 256);

#[repr(C)]
pub(super) struct CaptionInput {
    bytes: [u8; 56],
    len: u8,
}

impl CaptionInput {
    pub fn new(text: &[u8]) -> Self {
        let mut bytes = [0; 56];
        let len = text.len().min(bytes.len());
        if text.len() > len {
            // At 124 pixels, the three-pixel minimum pitch lets the caption
            // use at most 41 leading and 15 trailing glyphs. Any 16th
            // trailing glyph exceeds the suffix limit regardless of its width.
            bytes[..41].copy_from_slice(&text[..41]);
            bytes[41..].copy_from_slice(&text[text.len() - 15..]);
        } else {
            bytes[..len].copy_from_slice(text);
        }
        Self {
            bytes,
            len: len as u8,
        }
    }

    fn get(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

#[repr(C, u8)]
pub(super) enum Body {
    Empty,
    Overview {
        curve: Curve,
        name: [u8; 32],
        reason: CaptionInput,
        trim: i16,
        hint: bool,
        preference_failed: bool,
    },
    Graph {
        curve: Curve,
        band: Band,
        slot: u8,
        range: u8,
        center: u8,
        band_only: bool,
    },
    Bands([Band; 10]),
    Inspector {
        band: Band,
        slot: u8,
    },
    Number {
        field: Field,
        value: i32,
        initial: i32,
        preview: bool,
    },
    Presets {
        rows: [Option<Row>; 3],
        first: u16,
        count: u16,
        rejected: u16,
        active: Option<Id>,
    },
    Preamp {
        over_limit: bool,
    },
    Name([u8; 32]),
    Details {
        name: [u8; 32],
        path: [u8; 64],
        volume: [u8; 4],
        filters: u8,
        trim: i16,
        missing_preamp: bool,
    },
    Prompt {
        action: Action,
        invalid: bool,
        missing_preamp: bool,
    },
    Error {
        reason: CaptionInput,
        line: u16,
        retry: bool,
    },
}

/// Low five bits hold absolute Y, with the high bit marking a clipping tick.
#[repr(C)]
pub(super) struct Curve {
    pub points: [u8; 124],
    pub present: bool,
}

pub(super) fn fixed(n: i32, digits: u32, bytes: &mut [u8; 10]) -> &[u8] {
    let n_abs = n.unsigned_abs();
    let tenths = if digits == 2 { n_abs / 10 } else { n_abs };
    let len = decimal(tenths / 10, &mut bytes[1..7]).len();
    let start = 6 - len;
    bytes[start] = if n < 0 { b'-' } else { b'+' };
    bytes[7] = b'.';
    bytes[8] = b'0' + (tenths % 10) as u8;
    if digits == 2 {
        bytes[9] = b'0' + (n_abs % 10) as u8;
    }
    &bytes[start..8 + digits as usize]
}

pub(super) fn band_type(kind: Kind) -> &'static [u8] {
    match kind {
        Kind::Peak => b"PEAK",
        Kind::LowShelf => b"LOW SHELF",
        Kind::HighShelf => b"HIGH SHELF",
    }
}

pub(super) fn band_number(slot: usize) -> [u8; 2] {
    if slot == 9 {
        *b"10"
    } else {
        [b'0', b'1' + slot as u8]
    }
}

fn prompt_choices(
    action: Action,
    dirty: bool,
    invalid: bool,
    missing_preamp: bool,
    enabled: bool,
) -> &'static [&'static [u8]] {
    match action {
        Action::Exit => &[b"KEEP EDITING", b"DISCARD"],
        Action::Apply if dirty => &[b"KEEP EDITING", b"DISCARD THEN APPLY", b"DETAILS"],
        Action::Apply if invalid => &[b"CANCEL", b"DETAILS"],
        Action::Apply if missing_preamp => &[b"CANCEL", b"USE 0 DB", b"USE -24 DB", b"DETAILS"],
        Action::Apply if !enabled => &[
            b"CANCEL",
            b"ENABLE + APPLY",
            b"APPLY OFF",
            b"DETAILS",
            b"SAFE + ENABLE",
        ],
        Action::Apply => &[b"CANCEL", b"APPLY", b"SAFE PREAMP", b"DETAILS"],
        Action::Toggle if enabled => &[b"CANCEL", b"DISABLE"],
        Action::Toggle => &[b"CANCEL", b"ENABLE"],
        Action::Reset => &[b"CANCEL", b"RESET BAND"],
        Action::Delete => &[b"CANCEL", b"DELETE"],
        Action::Restore => &[b"CANCEL", b"RESTORE"],
        Action::New => &[b"KEEP EDITING", b"DISCARD"],
        Action::Trim => &[b"CANCEL", b"ALLOW INCREASE"],
    }
}

fn band_label(c: &mut Canvas<'_>, y: usize, slot: usize, band: Band) {
    let mut buf = [0; 10];
    c.ink(2, y, &band_number(slot), 1);
    c.ink(20, y, band_type(band.kind), 1);
    c.ink(71, y, decimal(band.hz.into(), &mut buf), 1);
    let gain = if band.enabled {
        fixed(band.gain.into(), 1, &mut buf)
    } else {
        b"OFF"
    };
    c.ink(125 - measure(gain), y, gain, 1);
}

fn first_row(focus: usize, count: usize) -> usize {
    focus.saturating_sub(1).min(count.saturating_sub(3))
}

fn menu(c: &mut Canvas<'_>, choices: &[&[u8]], focus: usize, service: &mut dyn FnMut()) {
    let first = first_row(focus, choices.len());
    for (line, label) in choices.iter().enumerate().skip(first).take(3) {
        c.marked(8 + (line - first) * 8, label, line == focus);
        service();
    }
}

impl Curve {
    fn draw(&self, c: &mut Canvas<'_>, expanded: bool, service: &mut dyn FnMut()) {
        let (top, middle, bottom) = if expanded { (7, 16, 25) } else { (8, 15, 22) };
        for x in (2..126).step_by(4) {
            c.pixel(x, middle);
        }
        if !self.present {
            return;
        }
        let mut previous = usize::from(self.points[0] & 31);
        for (index, &point) in self.points.iter().enumerate() {
            let x = index + 2;
            let y = usize::from(point & 31);
            c.vertical(x, y.min(previous), y.max(previous));
            if point & 0x80 != 0 {
                c.pixel(x, if y == top { top + 1 } else { bottom - 1 });
            }
            previous = y;
            if index % 16 == 0 {
                service();
            }
        }
    }

    fn marker(&self, c: &mut Canvas<'_>, center: u8, enabled: bool, band_only: bool) {
        if !self.present {
            return;
        }
        let center = usize::from(center).clamp(2, 125);
        let y = if enabled || band_only {
            usize::from(self.points[center - 2] & 31)
        } else {
            16
        };
        let x = center.clamp(4, 123) - 2;
        let y = y.clamp(9, 23) - 2;
        c.marker(x, y, enabled);
    }
}

fn filename(c: &mut Canvas<'_>, y: usize, name: &[u8], idle: Option<u16>) {
    let offset = idle.map_or(0, |idle| {
        let tail = name.len().saturating_sub(18);
        let cycle = tail * 2 + 14;
        let step = usize::from(idle / 100) % cycle;
        step.saturating_sub(7).min(tail).min(cycle - step)
    });
    let mut x = 15;
    for &byte in &name[offset..] {
        let byte = if byte.is_ascii_graphic() || byte == b' ' {
            byte
        } else {
            b'?'
        };
        if x + pitch(byte) > 101 {
            break;
        }
        x = c.ink(x, y, &[byte], 1);
    }
}

impl EqSnapshot {
    fn title(&self) -> &[u8] {
        match self.screen {
            Screen::Sources => b"PRESET SOURCES",
            Screen::Presets => SOURCES[self.source as usize],
            Screen::Bands => b"EDIT BANDS",
            Screen::Graph => b"RESPONSE",
            Screen::Compare => b"COMPARE / UNMATCHED",
            Screen::Manage => b"MANAGE PRESET",
            Screen::Name => b"PRESET NAME",
            Screen::Details => b"PROFILE DETAILS",
            Screen::Error => b"EQ STATUS",
            Screen::Overview => match &self.body {
                Body::Overview { name, .. } => trimmed(name),
                _ => unreachable!(),
            },
            Screen::Inspector => match &self.body {
                Body::Inspector { band, .. } => band_type(band.kind),
                _ => unreachable!(),
            },
            Screen::Curve => match self.body {
                Body::Graph {
                    band_only: true, ..
                } => b"BAND ONLY",
                _ => b"ALL BANDS",
            },
            Screen::Number => match self.body {
                Body::Number {
                    field: Field::Hz, ..
                } => b"FREQUENCY / HZ",
                Body::Number {
                    field: Field::Gain, ..
                } => b"GAIN / DB",
                Body::Number {
                    field: Field::Q, ..
                } => b"Q",
                Body::Number {
                    field: Field::Kind, ..
                } => b"TYPE",
                _ => b"PREAMP / DB",
            },
            Screen::Preamp => match self.body {
                Body::Preamp { over_limit: true } => b"LIMIT: REDUCE BOOST",
                _ => b"HEADROOM",
            },
            Screen::Prompt => match self.body {
                Body::Prompt {
                    action: Action::Exit | Action::New,
                    ..
                } => b"UNSAVED EDITS",
                Body::Prompt {
                    action: Action::Apply,
                    ..
                } if self.dirty => b"REPLACE DRAFT?",
                Body::Prompt {
                    action: Action::Apply,
                    missing_preamp: true,
                    ..
                } => b"MISSING PREAMP",
                Body::Prompt {
                    action: Action::Apply,
                    ..
                } => b"APPLY PROFILE?",
                Body::Prompt {
                    action: Action::Toggle,
                    ..
                } if self.enabled => b"DISABLE EQ?",
                Body::Prompt {
                    action: Action::Toggle,
                    ..
                } => b"ENABLE EQ?",
                Body::Prompt {
                    action: Action::Reset,
                    ..
                } => b"RESET BAND?",
                Body::Prompt {
                    action: Action::Delete,
                    ..
                } => b"DELETE PRESET?",
                Body::Prompt {
                    action: Action::Restore,
                    ..
                } => b"RESTORE PROFILE?",
                Body::Prompt {
                    action: Action::Trim,
                    ..
                } => b"RAISE OUTPUT?",
                _ => unreachable!(),
            },
        }
    }

    fn overview_action<'a>(
        &self,
        reason: &'a [u8],
        hint: bool,
        preference_failed: bool,
    ) -> &'a [u8] {
        match usize::from(self.focus) {
            _ if self.signal == SignalState::Skip && !reason.is_empty() => reason,
            _ if preference_failed => b"SETTINGS UNSAVED",
            0 if self.enabled => b"DISABLE",
            0 => b"ENABLE",
            8 => match self.signal {
                SignalState::Skip | SignalState::Error => b"WHY",
                SignalState::On if self.clip || self.risk => b"FIX",
                _ => b"HEADROOM",
            },
            _ if hint => b"PREV DRY / NEXT WET",
            i => OVERVIEW[i],
        }
    }

    /// Clear and paint a complete EQ panel into a 128 × 32 MSB-first row
    /// buffer. Service is synchronous at the resident renderer boundaries.
    pub fn render_packed(&self, bytes: &mut [u8; 512], service: &mut dyn FnMut()) {
        for (index, row) in bytes.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            row.fill(if index == 6 { 0xff } else { 0 });
        }
        let mut c = Canvas(bytes);
        let status: &[u8] = match self.signal {
            SignalState::Off => b"OFF",
            SignalState::Dry => b"DRY",
            SignalState::Error => b"ERR",
            SignalState::Skip => b"SKIP",
            SignalState::On if self.clip => b"CLIP",
            SignalState::On if self.risk => b"RISK",
            SignalState::On => b"ON",
        };
        let chip = 126 - measure(status);
        let start = if let Body::Inspector { slot, .. } = &self.body {
            c.ink(2, 0, &band_number(usize::from(*slot)), 1) + 3
        } else {
            2
        };
        c.caption(start, 0, self.title(), chip.saturating_sub(start + 4));
        c.ink(chip, 0, status, 1);
        c.header_chip(chip - 2);
        if self.dirty {
            c.ink(chip - 8, 0, b"*", 1);
        }
        service();

        if self.saving {
            c.ink(2, 9, b"SAVING TO INTERNAL", 1);
            c.ink(2, 25, b"BACK TO CANCEL", 1);
            return;
        }

        let focus = usize::from(self.focus);
        let mut buf = [0; 10];
        match &self.body {
            Body::Overview {
                curve,
                reason,
                trim,
                hint,
                preference_failed,
                ..
            } => {
                curve.draw(&mut c, false, service);
                let action = self.overview_action(reason.get(), *hint, *preference_failed);
                c.caption(2, 25, action, if *hint { 102 } else { 75 });
                let trim = fixed((*trim).into(), 1, &mut buf);
                c.ink(126 - measure(trim), 25, trim, 1);
                if !*hint {
                    c.ink(79, 25, b"PRE", 1);
                }
                c.invert(24, 8);
            }
            Body::Graph {
                curve,
                band,
                slot,
                range,
                center,
                band_only,
            } => {
                curve.draw(&mut c, true, service);
                curve.marker(
                    &mut c,
                    *center,
                    band.enabled,
                    self.screen == Screen::Curve && *band_only,
                );
                if focus == 10 {
                    let ranges: [&[u8]; 3] = [b"RANGE 6 DB", b"RANGE 12 DB", b"RANGE 24 DB"];
                    c.marked(25, ranges[usize::from(*range)], true);
                } else {
                    band_label(&mut c, 27, usize::from(*slot), *band);
                }
            }
            Body::Bands(bands) => {
                let first = first_row(focus, bands.len());
                for (line, &band) in bands[first..first + 3].iter().enumerate() {
                    let y = 8 + line * 8;
                    band_label(&mut c, y + 1, first + line, band);
                    if first + line == focus {
                        c.invert(y, 7);
                    }
                    service();
                }
            }
            Body::Inspector { band, .. } => {
                let mut labels: [&[u8]; 8] = FIELDS.try_into().unwrap();
                labels[4] = if band.enabled {
                    b"ENABLED ON"
                } else {
                    b"ENABLED OFF"
                };
                menu(&mut c, &labels, focus, service);
            }
            Body::Number {
                field: Field::Kind,
                value,
                initial,
                ..
            } => {
                menu(
                    &mut c,
                    &[b"PEAK", b"LOW SHELF", b"HIGH SHELF"],
                    *value as usize,
                    service,
                );
                let y = 9 + 8 * *initial as usize;
                if value != initial {
                    c.ink(116, y, b"*", 1);
                } else {
                    c.body_star(116, y);
                }
            }
            Body::Number {
                field,
                value,
                preview,
                ..
            } => {
                let value = match field {
                    Field::Hz => decimal(*value as u32, &mut buf),
                    Field::Q => &fixed(*value, 2, &mut buf)[1..],
                    _ => fixed(*value, 1, &mut buf),
                };
                c.ink((128 - measure(value) * 2) / 2, 11, value, 2);
                c.invert(9, 13);
                c.ink(
                    2,
                    25,
                    if *preview {
                        b"SET / HOLD UNDO"
                    } else {
                        b"SET TO APPLY"
                    },
                    1,
                );
            }
            Body::Presets {
                rows,
                first,
                count,
                rejected,
                active,
            } => {
                let total = if self.source == Source::BuiltIn {
                    NAMES.len()
                } else {
                    usize::from(*count) + 1
                };
                let start = first_row(focus, total);
                for line in 0..(total - start).min(3) {
                    let index = start + line;
                    let y = 9 + line * 8;
                    let idle = (focus == index).then_some(self.idle);
                    if self.source == Source::BuiltIn {
                        self.preset_label(
                            &mut c,
                            y,
                            true,
                            *active == Some(Id::BuiltIn(index as u8)),
                        );
                        filename(&mut c, y, NAMES[index].as_bytes(), idle);
                    } else if index == 0 {
                        if self.source == Source::User {
                            c.ink(2, y, b"NEW", 1);
                        } else {
                            c.ink(2, y, b"RESCAN", 1);
                            let x = c.ink(45, y, decimal((*count).into(), &mut buf), 1);
                            let x = c.ink(x + 2, y, b"FILES", 1);
                            let x = c.ink(x + 5, y, decimal((*rejected).into(), &mut buf), 1);
                            c.ink(x + 2, y, b"BAD", 1);
                        }
                    } else if let Some(Some(row)) =
                        rows.get(index.wrapping_sub(usize::from(*first)))
                    {
                        self.preset_label(&mut c, y, row.valid, *active == Some(row.id));
                        filename(&mut c, y, trimmed(&row.name), idle);
                        c.ink(103, y, trimmed(&row.volume), 1);
                    }
                    if focus == index {
                        c.invert(y - 1, 7);
                    }
                    service();
                }
            }
            Body::Preamp { .. } => menu(&mut c, HEADROOM, focus, service),
            Body::Name(name) => {
                c.caption(2, 9, trimmed(name), 124);
                let choice = CHARS
                    .get(focus)
                    .map(core::slice::from_ref)
                    .unwrap_or(b"DONE");
                c.marked(16, choice, true);
                c.ink(2, 25, b"PREV ERASE / NEXT DONE", 1);
            }
            Body::Details {
                name,
                path,
                volume,
                filters,
                trim,
                missing_preamp,
            } => {
                let path = trimmed(path);
                let offset = (focus * 17).min(path.len());
                c.caption(2, 9, trimmed(name), 124);
                c.caption(2, 17, &path[offset..], 124);
                let x = c.ink(2, 25, trimmed(volume), 1) + 4;
                let x = c.ink(x, 25, decimal((*filters).into(), &mut buf), 1);
                let x = c.ink(x + 2, 25, b"FILTERS PRE", 1);
                let trim = if *missing_preamp {
                    b"NONE"
                } else {
                    fixed((*trim).into(), 1, &mut buf)
                };
                c.ink(x + 2, 25, trim, 1);
            }
            Body::Prompt {
                action,
                invalid,
                missing_preamp,
            } => {
                menu(
                    &mut c,
                    prompt_choices(*action, self.dirty, *invalid, *missing_preamp, self.enabled),
                    focus,
                    service,
                );
            }
            Body::Error {
                reason,
                line,
                retry,
            } => {
                c.caption(2, 9, reason.get(), 124);
                if *line != 0 {
                    c.ink(2, 17, b"LINE", 1);
                    c.ink(27, 17, decimal((*line).into(), &mut buf), 1);
                }
                c.marked(
                    24,
                    if *retry && focus == 0 {
                        b"RETRY"
                    } else {
                        b"BACK"
                    },
                    true,
                );
            }
            Body::Empty => match self.screen {
                Screen::Sources => menu(&mut c, SOURCES, focus, service),
                Screen::Compare => {
                    c.marked(8, b"DRY", focus == 0);
                    c.marked(
                        16,
                        if self.enabled {
                            b"WET"
                        } else {
                            b"WET / ENABLE FIRST"
                        },
                        focus == 1,
                    );
                    c.ink(2, 25, b"PREV DRY / NEXT WET", 1);
                }
                Screen::Manage => {
                    let mut labels: [&[u8]; 5] = MANAGE.try_into().unwrap();
                    if self.enabled {
                        labels[4] = b"DELETE / DISABLE FIRST";
                    }
                    menu(&mut c, &labels, focus, service);
                }
                _ => (),
            },
        }
        if self.idle >= 150 && self.screen != Screen::Error && self.busy {
            for (x, y) in [(1, 30), (2, 31), (3, 30)] {
                c.pixel(x, y);
            }
        }
        service();
    }

    fn preset_label(&self, c: &mut Canvas<'_>, y: usize, valid: bool, active: bool) {
        let label: &[u8] = if !valid {
            b"!"
        } else if active && self.dirty {
            b"*"
        } else if active {
            b"+"
        } else {
            b""
        };
        c.ink(2, y, label, 1);
    }
}
