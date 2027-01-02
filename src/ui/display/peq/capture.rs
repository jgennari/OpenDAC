use super::renderer::{Body, CaptionInput, Curve};
use super::{EqSnapshot, Equalizer, Framebuffer, Screen, Ui};
use crate::ui::Page;

impl EqSnapshot {
    /// Capture the current EQ screen while the OLED is awake. The snapshot
    /// survives subsequent UI changes and can be rendered repeatedly.
    #[inline(never)]
    pub fn capture(ui: &Ui) -> Option<Self> {
        if ui.asleep || ui.page != Page::Equalizer {
            return None;
        }

        let eq = &ui.peq;
        let saving = eq.screen != Screen::Error && eq.write_pending();
        Some(Self {
            body: body(eq, saving),
            screen: eq.screen,
            source: eq.source,
            focus: eq.focus as u16,
            idle: eq.idle,
            signal: eq.engine.signal,
            clip: eq.engine.clip,
            risk: eq.engine.risk,
            dirty: eq.dirty(),
            busy: eq.busy(),
            saving,
            enabled: eq.enabled,
        })
    }

    /// Clear and draw the EQ panel, servicing audio at the resident drawing
    /// boundaries. Global overlays belong to the caller.
    pub fn render(&self, frame: &mut Framebuffer, service: &mut dyn FnMut()) {
        self.render_packed(&mut frame.bytes, service);
    }
}

fn curve(eq: &Equalizer, expanded: bool, saving: bool) -> Curve {
    let mut points = [0; 124];
    let samples = eq.curve.as_ref().filter(|_| !saving);
    if let Some(samples) = samples {
        let (top, middle, bottom, max) = if expanded {
            (7, 16, 25, [60, 120, 240][eq.range])
        } else {
            (8, 15, 22, 60)
        };
        for (index, (point, &db)) in points.iter_mut().zip(samples).enumerate() {
            let db = i32::from(db);
            let y = (middle - db * (bottom - middle) / max).clamp(top, bottom);
            *point = y as u8
                | if index % 4 == 0 && db.abs() > max {
                    0x80
                } else {
                    0
                };
        }
    }
    Curve {
        points,
        present: samples.is_some(),
    }
}

fn body(eq: &Equalizer, saving: bool) -> Body {
    match eq.screen {
        Screen::Overview => Body::Overview {
            curve: curve(eq, false, saving),
            name: eq.active.name,
            reason: CaptionInput::new(if !saving && eq.reason_ms != 0 {
                eq.engine.reason
            } else {
                b""
            }),
            trim: eq.engine.trim,
            hint: eq.hint != 0,
            preference_failed: eq.preference_failed,
        },
        Screen::Graph | Screen::Curve => Body::Graph {
            curve: curve(eq, true, saving),
            band: eq.draft.bands[eq.slot],
            slot: eq.slot as u8,
            range: eq.range as u8,
            center: eq.centers[eq.slot],
            band_only: eq.band_only,
        },
        Screen::Inspector => Body::Inspector {
            band: eq.draft.bands[eq.slot],
            slot: eq.slot as u8,
        },
        Screen::Number => Body::Number {
            field: eq.field,
            value: eq.value,
            initial: eq.initial,
            preview: eq.live_preview,
        },
        Screen::Preamp => Body::Preamp {
            over_limit: eq.engine.required.is_some_and(|required| required > 240),
        },
        Screen::Prompt => Body::Prompt {
            action: eq.confirmation,
            invalid: eq
                .candidate
                .as_ref()
                .is_some_and(|preset| !preset.row.valid),
            missing_preamp: eq
                .candidate
                .as_ref()
                .is_some_and(|preset| preset.missing_preamp),
        },
        _ if saving => Body::Empty,
        Screen::Bands => Body::Bands(eq.draft.bands),
        Screen::Presets => Body::Presets {
            rows: eq.rows.rows,
            first: eq.rows.first,
            count: eq.rows.count,
            rejected: eq.rows.rejected,
            active: eq.active.valid.then_some(eq.active.id),
        },
        Screen::Name => Body::Name(eq.name),
        Screen::Details => match &eq.candidate {
            Some(preset) => Body::Details {
                name: preset.row.name,
                path: preset.path,
                volume: preset.row.volume,
                filters: preset.filters,
                trim: preset.profile.preamp,
                missing_preamp: preset.missing_preamp,
            },
            None => Body::Empty,
        },
        Screen::Error => Body::Error {
            reason: CaptionInput::new(eq.error),
            line: eq.error_line,
            retry: eq.storage.is_some(),
        },
        _ => Body::Empty,
    }
}
