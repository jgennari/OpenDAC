use super::renderer::{
    BandRow, Body, Caption, Curve, GraphFooter, PresetRow, Text, pitch, title_width,
};
use super::{
    CHARS, EqSnapshot, Equalizer, FIELDS, Field, Framebuffer, HEADROOM, MANAGE, SOURCES, Screen,
    Source, Ui, band_number, band_type, decimal, fixed, overview_action, status, title, trimmed,
};
use crate::ui::Page;

impl EqSnapshot {
    /// Capture the current EQ screen while the OLED is awake. The snapshot
    /// survives subsequent UI changes and can be rendered repeatedly.
    pub fn capture(ui: &Ui) -> Option<Self> {
        if ui.asleep || ui.page != Page::Equalizer {
            return None;
        }

        let eq = &ui.peq;
        let dirty = eq.dirty();
        let status = status(eq);
        let inspector = if eq.screen == Screen::Inspector {
            Text::new(&band_number(eq.slot))
        } else {
            Text::new(b"")
        };
        let saving = eq.screen != Screen::Error && eq.write_pending();
        Some(Self {
            body: if saving {
                Body::Saving
            } else {
                body(eq, dirty)
            },
            title: Caption::compact(title(eq), title_width(inspector.get(), status)),
            status: Text::new(status),
            inspector,
            dirty,
            busy: eq.idle >= 150 && eq.screen != Screen::Error && eq.busy(),
        })
    }

    /// Clear and draw the EQ panel, servicing audio at the same drawing
    /// boundaries as the resident renderer. Global overlays belong to the
    /// caller. Neither argument is retained after return.
    pub fn render(&self, frame: &mut Framebuffer, service: &mut dyn FnMut()) {
        self.render_packed(&mut frame.bytes, service);
    }
}

fn band_row(eq: &Equalizer, slot: usize) -> BandRow {
    let band = eq.draft.bands[slot];
    let mut buf = [0; 10];
    BandRow {
        number: Text::new(&band_number(slot)),
        kind: Text::new(band_type(band.kind)),
        hz: Text::new(decimal(band.hz.into(), &mut buf)),
        gain: Text::new(if band.enabled {
            fixed(band.gain.into(), 1, &mut buf)
        } else {
            b"OFF"
        }),
    }
}

fn curve(eq: &Equalizer, expanded: bool) -> Curve {
    let (top, middle, bottom) = if expanded { (7, 16, 25) } else { (8, 15, 22) };
    let max = [60, 120, 240][if expanded { eq.range } else { 0 }];
    let mut data = Curve {
        points: [0; 124],
        present: eq.curve.is_some(),
        marker_x: 0,
        marker_y: 0,
        marker_dot: false,
    };
    if let Some(samples) = &eq.curve {
        for (index, (point, &db)) in data.points.iter_mut().zip(samples).enumerate() {
            let db = i32::from(db);
            let scaled = db * (bottom - middle) / max;
            let y = (middle - scaled).clamp(top, bottom);
            let clipped = index % 4 == 0 && db.abs() > max;
            *point = y as u8 | if clipped { 0x80 } else { 0 };
        }
        if expanded {
            data.marker_x = eq.centers[eq.slot].clamp(2, 125);
            data.marker_dot = eq.draft.bands[eq.slot].enabled;
            data.marker_y = if data.marker_dot || (eq.screen == Screen::Curve && eq.band_only) {
                data.points[usize::from(data.marker_x) - 2] & 31
            } else {
                middle as u8
            };
        }
    }
    data
}

fn menu(choices: &[&[u8]], focus: usize, original_kind: Option<(u8, bool)>) -> Body {
    let first = focus.saturating_sub(1).min(choices.len().saturating_sub(3));
    let visible = &choices[first..(first + 3).min(choices.len())];
    let mut rows = [Text::new(b""); 3];
    for (row, label) in rows.iter_mut().zip(visible) {
        *row = Text::new(label);
    }
    Body::Menu {
        rows,
        count: visible.len() as u8,
        selected: selection(focus, first),
        star_y: original_kind.map_or(0, |(kind, _)| 9 + 8 * kind),
        star_small: original_kind.is_some_and(|(_, small)| small),
    }
}

fn selection(focus: usize, first: usize) -> u8 {
    match focus.checked_sub(first) {
        Some(line @ 0..=2) => line as u8,
        _ => u8::MAX,
    }
}

fn presets(eq: &Equalizer, dirty: bool) -> Body {
    let total = if eq.source == Source::BuiltIn {
        7
    } else {
        usize::from(eq.rows.count) + 1
    };
    let first = eq.focus.saturating_sub(1).min(total.saturating_sub(3));
    let count = (total - first).min(3);
    let mut rows = [PresetRow::Empty, PresetRow::Empty, PresetRow::Empty];
    let mut buf = [0; 10];
    for (line, entry) in rows.iter_mut().take(count).enumerate() {
        let line = first + line;
        *entry = if let Some(row) = eq.row_at(line) {
            let active = eq.active.id == row.id && eq.active.valid;
            let badge: &[u8] = if !row.valid {
                b"!"
            } else if active && dirty {
                b"*"
            } else if active {
                b"+"
            } else {
                b""
            };
            let name = trimmed(&row.name);
            let offset = if eq.focus == line {
                let tail = name.len().saturating_sub(18);
                let cycle = tail * 2 + 14;
                let step = usize::from(eq.idle / 100) % cycle;
                step.saturating_sub(7).min(tail).min(cycle - step)
            } else {
                0
            };
            let mut window = [0; 32];
            let mut width = 0;
            let mut len = 0;
            for &byte in &name[offset..] {
                let byte = if byte.is_ascii_graphic() || byte == b' ' {
                    byte
                } else {
                    b'?'
                };
                width += pitch(byte);
                if width > 86 {
                    break;
                }
                window[len] = byte;
                len += 1;
            }
            PresetRow::Named {
                badge: Text::new(badge),
                name: Text::new(&window[..len]),
                volume: Text::new(trimmed(&row.volume)),
            }
        } else if line == 0 && eq.source == Source::Imported {
            PresetRow::Rescan {
                files: Text::new(decimal(eq.rows.count.into(), &mut buf)),
                rejected: Text::new(decimal(eq.rows.rejected.into(), &mut buf)),
            }
        } else if line == 0 {
            PresetRow::New
        } else {
            PresetRow::Empty
        };
    }
    Body::Presets {
        rows,
        count: count as u8,
        selected: selection(eq.focus, first),
    }
}

fn body(eq: &Equalizer, dirty: bool) -> Body {
    let mut buf = [0; 10];
    match eq.screen {
        Screen::Overview => Body::Overview {
            curve: curve(eq, false),
            action: Caption::compact(overview_action(eq), if eq.hint == 0 { 75 } else { 102 }),
            trim: Text::new(fixed(eq.engine.trim.into(), 1, &mut buf)),
            hint: eq.hint != 0,
        },
        Screen::Graph | Screen::Curve => Body::Graph {
            curve: curve(eq, true),
            footer: if eq.focus == 10 {
                let ranges: [&[u8]; 3] = [b"RANGE 6 DB", b"RANGE 12 DB", b"RANGE 24 DB"];
                GraphFooter::Range(Text::new(ranges[eq.range]))
            } else {
                GraphFooter::Band(band_row(eq, eq.slot))
            },
        },
        Screen::Bands => {
            let first = eq.focus.saturating_sub(1).min(7);
            Body::Bands {
                rows: core::array::from_fn(|line| band_row(eq, first + line)),
                selected: selection(eq.focus, first),
            }
        }
        Screen::Inspector => {
            let mut labels: [&[u8]; 8] = FIELDS.try_into().unwrap();
            labels[4] = if eq.draft.bands[eq.slot].enabled {
                b"ENABLED ON"
            } else {
                b"ENABLED OFF"
            };
            menu(&labels, eq.focus, None)
        }
        Screen::Number if eq.field == Field::Kind => menu(
            &[b"PEAK", b"LOW SHELF", b"HIGH SHELF"],
            eq.value as usize,
            Some((eq.initial as u8, eq.value != eq.initial)),
        ),
        Screen::Number => {
            let value = match eq.field {
                Field::Hz => decimal(eq.value as u32, &mut buf),
                Field::Q => &fixed(eq.value, 2, &mut buf)[1..],
                _ => fixed(eq.value, 1, &mut buf),
            };
            Body::Number {
                value: Text::new(value),
                preview: eq.live_preview,
            }
        }
        Screen::Sources => menu(SOURCES, eq.focus, None),
        Screen::Presets => presets(eq, dirty),
        Screen::Preamp => menu(HEADROOM, eq.focus, None),
        Screen::Compare => Body::Compare {
            enabled: eq.enabled,
            focus: eq.focus as u8,
        },
        Screen::Manage => {
            let mut labels: [&[u8]; 5] = MANAGE.try_into().unwrap();
            if eq.enabled {
                labels[4] = b"DELETE / DISABLE FIRST";
            }
            menu(&labels, eq.focus, None)
        }
        Screen::Name => Body::Name {
            name: Caption::compact(trimmed(&eq.name), 124),
            choice: Text::new(
                CHARS
                    .get(eq.focus)
                    .map(core::slice::from_ref)
                    .unwrap_or(b"DONE"),
            ),
        },
        Screen::Prompt => menu(eq.prompt_choices(), eq.focus, None),
        Screen::Details => match &eq.candidate {
            Some(preset) => {
                let path = trimmed(&preset.path);
                let offset = (eq.focus * 17).min(path.len());
                Body::Details {
                    name: Caption::compact(trimmed(&preset.row.name), 124),
                    path: Caption::compact(&path[offset..], 124),
                    volume: Text::new(trimmed(&preset.row.volume)),
                    filters: Text::new(decimal(preset.filters.into(), &mut buf)),
                    trim: Text::new(if preset.missing_preamp {
                        b"NONE"
                    } else {
                        fixed(preset.profile.preamp.into(), 1, &mut buf)
                    }),
                }
            }
            None => Body::EmptyDetails,
        },
        Screen::Error => Body::Error {
            reason: Caption::compact(eq.error, 124),
            line: Text::new(if eq.error_line == 0 {
                b""
            } else {
                decimal(eq.error_line.into(), &mut buf)
            }),
            retry: eq.storage.is_some() && eq.focus == 0,
        },
    }
}
