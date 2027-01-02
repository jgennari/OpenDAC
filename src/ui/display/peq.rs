// The snapshot API is staged for reexport by the overlay integration.
#[allow(dead_code)]
mod capture;
#[allow(dead_code)]
mod renderer;
#[allow(unused_imports)]
pub use renderer::EqSnapshot;

use super::{Framebuffer, Ui, caption, decimal, ink, measure};
use crate::peq::{Band, Kind};
use crate::ui::peq::{
    Action, CHARS, Equalizer, FIELDS, Field, HEADROOM, MANAGE, OVERVIEW, SOURCES, Screen,
    SignalState, Source,
};

pub(super) fn trimmed(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len())]
}

pub(super) fn badge(frame: &mut Framebuffer, x: usize, y: usize, signal: SignalState) {
    let rows = match signal {
        SignalState::Off => return,
        SignalState::On => &[0b10101, 0b11101, 0b10111, 0b11101, 0b10101],
        SignalState::Dry => &[0b11110, 0b10001, 0b10001, 0b10001, 0b11110],
        SignalState::Skip => &[0b00001, 0b00010, 0b00100, 0b01000, 0b10000],
        SignalState::Error => &[0b00100, 0b00100, 0b00100, 0, 0b00100],
    };
    frame.icon(x + 1, y, 5, rows);
}

fn status(eq: &Equalizer) -> &'static [u8] {
    match eq.engine.signal {
        SignalState::Off => b"OFF",
        SignalState::Dry => b"DRY",
        SignalState::Error => b"ERR",
        SignalState::Skip => b"SKIP",
        SignalState::On if eq.engine.clip => b"CLIP",
        SignalState::On if eq.engine.risk => b"RISK",
        SignalState::On => b"ON",
    }
}

fn invert(frame: &mut Framebuffer, y: usize, height: usize) {
    for byte in &mut frame.bytes[y * 16..(y + height) * 16] {
        *byte = !*byte;
    }
}

fn mark(frame: &mut Framebuffer, y: usize, text: &[u8], focus: bool) {
    ink(frame, 2, y + 1, text, true, 1);
    if focus {
        invert(frame, y, 7);
    }
}

fn menu(frame: &mut Framebuffer, choices: &[&[u8]], focus: usize, service: &mut dyn FnMut()) {
    let first = focus.saturating_sub(1).min(choices.len().saturating_sub(3));
    for (line, label) in choices.iter().enumerate().skip(first).take(3) {
        mark(frame, 8 + (line - first) * 8, label, line == focus);
        service();
    }
}

fn fixed(n: i32, digits: u32, bytes: &mut [u8; 10]) -> &[u8] {
    let div = if digits == 1 { 10 } else { 100 };
    let n_abs = n.unsigned_abs();
    let len = decimal(n_abs / div, &mut bytes[..6]).len();
    let end = len + 1;
    bytes.copy_within(6 - len..6, 1);
    bytes[0] = if n < 0 { b'-' } else { b'+' };
    bytes[end] = b'.';
    bytes[end + 1] = b'0' + ((n_abs % div) / (div / 10)) as u8;
    if digits == 2 {
        bytes[end + 2] = b'0' + (n_abs % 10) as u8;
    }
    &bytes[..end + 1 + digits as usize]
}

fn band_type(kind: Kind) -> &'static [u8] {
    match kind {
        Kind::Peak => b"PEAK",
        Kind::LowShelf => b"LOW SHELF",
        Kind::HighShelf => b"HIGH SHELF",
    }
}

fn band_number(slot: usize) -> [u8; 2] {
    [
        b'0' + ((slot + 1) / 10) as u8,
        b'0' + ((slot + 1) % 10) as u8,
    ]
}

fn band_label(frame: &mut Framebuffer, y: usize, slot: usize, band: Band) {
    let mut bytes = [0; 10];
    ink(frame, 2, y, &band_number(slot), true, 1);
    ink(frame, 20, y, band_type(band.kind), true, 1);
    ink(
        frame,
        71,
        y,
        decimal(u32::from(band.hz), &mut bytes),
        true,
        1,
    );
    let gain = if band.enabled {
        fixed(i32::from(band.gain), 1, &mut bytes)
    } else {
        b"OFF"
    };
    ink(frame, 125 - measure(gain, true), y, gain, true, 1);
}

fn response(frame: &mut Framebuffer, eq: &Equalizer, expanded: bool, service: &mut dyn FnMut()) {
    let (top, middle, bottom) = if expanded { (7, 16, 25) } else { (8, 15, 22) };
    let max = [60, 120, 240][if expanded { eq.range } else { 0 }];
    let ordinate = |db: i16| {
        let scaled = i32::from(db) * (bottom - middle) / max;
        (middle - scaled).clamp(top, bottom) as usize
    };
    for x in (2..126).step_by(4) {
        frame.set(x, middle as usize, true);
    }
    let mut marker_y = middle as usize;
    let marker_x = usize::from(eq.centers[eq.slot]).clamp(2, 125);
    if let Some(curve) = &eq.curve {
        let mut previous = ordinate(curve[0]);
        for (index, &db) in curve.iter().enumerate() {
            let x = index + 2;
            let y = ordinate(db);
            frame.fill(x, y.min(previous), 1, 1 + y.abs_diff(previous), true);
            if index % 4 == 0 && i32::from(db).abs() > max {
                frame.set(
                    x,
                    if i32::from(db) > max {
                        top + 1
                    } else {
                        bottom - 1
                    } as usize,
                    true,
                );
            }
            previous = y;
            if index % 16 == 0 {
                service();
            }
        }
        if eq.draft.bands[eq.slot].enabled || (eq.screen == Screen::Curve && eq.band_only) {
            marker_y = ordinate(curve[marker_x - 2]);
        }
    }
    if expanded && eq.curve.is_some() {
        let x = marker_x.clamp(4, 123) - 2;
        let y = marker_y.clamp(top as usize + 2, bottom as usize - 2) - 2;
        frame.fill(x, y, 5, 5, true);
        frame.fill(x + 1, y + 1, 3, 3, false);
        if eq.draft.bands[eq.slot].enabled {
            frame.set(x + 2, y + 2, true);
        }
    }
}

fn filename(frame: &mut Framebuffer, y: usize, bytes: &[u8], offset: usize) {
    let name = trimmed(bytes);
    let mut window = [0; 32];
    let count = name.len().min(window.len());
    for (dest, byte) in window.iter_mut().zip(name.iter().copied()) {
        *dest = if byte.is_ascii_graphic() || byte == b' ' {
            byte
        } else {
            b'?'
        };
    }
    let mut x = 15;
    for byte in &window[offset.min(count)..count] {
        let width = measure(core::slice::from_ref(byte), true) + 1;
        if x + width > 101 {
            break;
        }
        x = ink(frame, x, y, core::slice::from_ref(byte), true, 1);
    }
}

fn title(eq: &Equalizer) -> &[u8] {
    match eq.screen {
        Screen::Overview => trimmed(&eq.active.name),
        Screen::Sources => b"PRESET SOURCES",
        Screen::Presets => SOURCES[eq.source as usize],
        Screen::Bands => b"EDIT BANDS",
        Screen::Graph => b"RESPONSE",
        Screen::Inspector => band_type(eq.draft.bands[eq.slot].kind),
        Screen::Curve if eq.band_only => b"BAND ONLY",
        Screen::Curve => b"ALL BANDS",
        Screen::Number => match eq.field {
            Field::Hz => b"FREQUENCY / HZ",
            Field::Gain => b"GAIN / DB",
            Field::Q => b"Q",
            Field::Kind => b"TYPE",
            Field::Preamp => b"PREAMP / DB",
        },
        Screen::Preamp if eq.engine.required.is_some_and(|required| required > 240) => {
            b"LIMIT: REDUCE BOOST"
        }
        Screen::Preamp => b"HEADROOM",
        Screen::Compare => b"COMPARE / UNMATCHED",
        Screen::Manage => b"MANAGE PRESET",
        Screen::Name => b"PRESET NAME",
        Screen::Details => b"PROFILE DETAILS",
        Screen::Prompt => match eq.confirmation {
            Action::Exit | Action::New => b"UNSAVED EDITS",
            Action::Apply if eq.dirty() => b"REPLACE DRAFT?",
            Action::Apply if eq.candidate.is_some_and(|p| p.missing_preamp) => b"MISSING PREAMP",
            Action::Apply => b"APPLY PROFILE?",
            Action::Toggle if eq.enabled => b"DISABLE EQ?",
            Action::Toggle => b"ENABLE EQ?",
            Action::Reset => b"RESET BAND?",
            Action::Delete => b"DELETE PRESET?",
            Action::Restore => b"RESTORE PROFILE?",
            Action::Trim => b"RAISE OUTPUT?",
        },
        Screen::Error => b"EQ STATUS",
    }
}

fn overview_action(eq: &Equalizer) -> &'static [u8] {
    match eq.focus {
        _ if eq.reason_ms != 0
            && eq.engine.signal == SignalState::Skip
            && !eq.engine.reason.is_empty() =>
        {
            eq.engine.reason
        }
        _ if eq.preference_failed => b"SETTINGS UNSAVED",
        0 if eq.enabled => b"DISABLE",
        0 => b"ENABLE",
        8 => eq.warning().unwrap_or(b"HEADROOM"),
        _ if eq.hint != 0 => b"PREV DRY / NEXT WET",
        i => OVERVIEW[i],
    }
}

pub(super) fn render(frame: &mut Framebuffer, ui: &Ui, service: &mut dyn FnMut()) {
    let eq = &ui.peq;
    let title = title(eq);
    let label = status(eq);
    let chip = 126 - measure(label, true);
    let start = if eq.screen == Screen::Inspector {
        ink(frame, 2, 0, &band_number(eq.slot), true, 1) + 3
    } else {
        2
    };
    caption(frame, start, 0, title, chip.saturating_sub(start + 4));
    ink(frame, chip, 0, label, true, 1);
    for y in 0..6 {
        for x in chip - 2..128 {
            frame.set(x, y, !frame.pixel(x, y));
        }
    }
    if eq.dirty() {
        ink(frame, chip - 8, 0, b"*", true, 1);
    }
    frame.fill(0, 6, 128, 1, true);
    service();

    if eq.screen != Screen::Error && eq.write_pending() {
        ink(frame, 2, 9, b"SAVING TO INTERNAL", true, 1);
        ink(frame, 2, 25, b"BACK TO CANCEL", true, 1);
        return;
    }

    match eq.screen {
        Screen::Overview => {
            response(frame, eq, false, service);
            let mut number = [0; 10];
            let action = overview_action(eq);
            caption(frame, 2, 25, action, if eq.hint == 0 { 75 } else { 102 });
            let trim = fixed(i32::from(eq.engine.trim), 1, &mut number);
            ink(frame, 126 - measure(trim, true), 25, trim, true, 1);
            if eq.hint == 0 {
                ink(frame, 79, 25, b"PRE", true, 1);
            }
            invert(frame, 24, 8);
        }
        Screen::Bands => {
            let first = eq.focus.saturating_sub(1).min(7);
            for (line, slot) in (first..first + 3).enumerate() {
                let y = 8 + line * 8;
                let selected = eq.focus == slot;
                band_label(frame, y + 1, slot, eq.draft.bands[slot]);
                if selected {
                    invert(frame, y, 7);
                }
                service();
            }
        }
        Screen::Graph | Screen::Curve => {
            response(frame, eq, true, service);
            if eq.focus == 10 {
                let range: &[u8] =
                    [b"RANGE 6 DB".as_slice(), b"RANGE 12 DB", b"RANGE 24 DB"][eq.range];
                mark(frame, 25, range, true);
            } else {
                band_label(frame, 27, eq.slot, eq.draft.bands[eq.slot]);
            }
        }
        Screen::Inspector => {
            let mut labels: [&[u8]; 8] = FIELDS.try_into().unwrap();
            labels[4] = if eq.draft.bands[eq.slot].enabled {
                b"ENABLED ON"
            } else {
                b"ENABLED OFF"
            };
            menu(frame, &labels, eq.focus, service);
        }
        Screen::Number => {
            let mut bytes = [0; 10];
            if eq.field == Field::Kind {
                let types = [b"PEAK".as_slice(), b"LOW SHELF", b"HIGH SHELF"];
                menu(frame, &types, eq.value as usize, service);
                ink(
                    frame,
                    116,
                    9 + 8 * eq.initial as usize,
                    b"*",
                    eq.value != eq.initial,
                    1,
                );
            } else {
                let value = match eq.field {
                    Field::Hz => decimal(eq.value as u32, &mut bytes),
                    Field::Q => &fixed(eq.value, 2, &mut bytes)[1..],
                    _ => fixed(eq.value, 1, &mut bytes),
                };
                ink(
                    frame,
                    (128 - measure(value, true) * 2) / 2,
                    11,
                    value,
                    true,
                    2,
                );
                invert(frame, 9, 13);
                let action: &[u8] = if eq.live_preview {
                    b"SET / HOLD UNDO"
                } else {
                    b"SET TO APPLY"
                };
                ink(frame, 2, 25, action, true, 1);
            }
        }
        Screen::Sources => menu(frame, SOURCES, eq.focus, service),
        Screen::Presets => {
            let count = if eq.source == Source::BuiltIn {
                7
            } else {
                eq.rows.count as usize + 1
            };
            let first = eq.focus.saturating_sub(1).min(count.saturating_sub(3));
            for line in first..(first + 3).min(count) {
                let y = 8 + (line - first) * 8;
                let focus = eq.focus == line;

                if let Some(row) = eq.row_at(line) {
                    let active = eq.active.id == row.id && eq.active.valid;
                    let label: &[u8] = if !row.valid {
                        b"!"
                    } else if active && eq.dirty() {
                        b"*"
                    } else if active {
                        b"+"
                    } else {
                        b""
                    };
                    ink(frame, 2, y + 1, label, true, 1);
                    let offset = if focus {
                        let tail = trimmed(&row.name).len().saturating_sub(18);
                        let cycle = (tail * 2 + 14).max(1);
                        let step = usize::from(eq.idle / 100) % cycle;
                        let forward = step.saturating_sub(7).min(tail);
                        forward.min(cycle - step)
                    } else {
                        0
                    };
                    filename(frame, y + 1, &row.name, offset);
                    ink(frame, 103, y + 1, trimmed(&row.volume), true, 1);
                } else if line == 0 {
                    let text = if eq.source == Source::User {
                        b"NEW".as_slice()
                    } else {
                        b"RESCAN"
                    };
                    ink(frame, 2, y + 1, text, true, 1);
                    if eq.source == Source::Imported {
                        let mut bytes = [0; 10];
                        let x = ink(
                            frame,
                            45,
                            y + 1,
                            decimal(eq.rows.count.into(), &mut bytes),
                            true,
                            1,
                        );
                        let x = ink(frame, x + 2, y + 1, b"FILES", true, 1);
                        let x = ink(
                            frame,
                            x + 5,
                            y + 1,
                            decimal(eq.rows.rejected.into(), &mut bytes),
                            true,
                            1,
                        );
                        ink(frame, x + 2, y + 1, b"BAD", true, 1);
                    }
                }
                if focus {
                    invert(frame, y, 7);
                }
                service();
            }
        }
        Screen::Preamp => menu(frame, HEADROOM, eq.focus, service),
        Screen::Compare => {
            mark(frame, 8, b"DRY", eq.focus == 0);
            mark(
                frame,
                16,
                if eq.enabled {
                    b"WET"
                } else {
                    b"WET / ENABLE FIRST"
                },
                eq.focus == 1,
            );
            ink(frame, 2, 25, b"PREV DRY / NEXT WET", true, 1);
        }
        Screen::Manage => {
            let mut labels: [&[u8]; 5] = MANAGE.try_into().unwrap();
            if eq.enabled {
                labels[4] = b"DELETE / DISABLE FIRST";
            }
            menu(frame, &labels, eq.focus, service);
        }
        Screen::Name => {
            caption(frame, 2, 9, trimmed(&eq.name), 124);
            let choice = CHARS
                .get(eq.focus)
                .map(core::slice::from_ref)
                .unwrap_or(b"DONE");
            mark(frame, 16, choice, true);
            ink(frame, 2, 25, b"PREV ERASE / NEXT DONE", true, 1);
        }
        Screen::Prompt => menu(frame, eq.prompt_choices(), eq.focus, service),
        Screen::Details => {
            if let Some(preset) = eq.candidate {
                let mut bytes = [0; 10];
                let path = trimmed(&preset.path);
                let offset = (eq.focus * 17).min(path.len());
                caption(frame, 2, 9, trimmed(&preset.row.name), 124);
                caption(frame, 2, 17, &path[offset..], 124);
                let x = ink(frame, 2, 25, trimmed(&preset.row.volume), true, 1) + 4;
                let x = ink(
                    frame,
                    x,
                    25,
                    decimal(preset.filters.into(), &mut bytes),
                    true,
                    1,
                );
                let x = ink(frame, x + 2, 25, b"FILTERS PRE", true, 1);
                let trim = if preset.missing_preamp {
                    b"NONE"
                } else {
                    fixed(preset.profile.preamp.into(), 1, &mut bytes)
                };
                ink(frame, x + 2, 25, trim, true, 1);
            }
        }
        Screen::Error => {
            caption(frame, 2, 9, eq.error, 124);
            if eq.error_line != 0 {
                let mut bytes = [0; 8];
                ink(frame, 2, 17, b"LINE", true, 1);
                ink(
                    frame,
                    27,
                    17,
                    decimal(eq.error_line.into(), &mut bytes),
                    true,
                    1,
                );
            }
            let action: &[u8] = if eq.storage.is_some() && eq.focus == 0 {
                b"RETRY"
            } else {
                b"BACK"
            };
            mark(frame, 24, action, true);
        }
    }
    if eq.idle >= 150 && eq.screen != Screen::Error && eq.busy() {
        frame.set(1, 30, true);
        frame.set(2, 31, true);
        frame.set(3, 30, true);
    }
    service();
}

#[cfg(test)]
mod parity;
