// The renderer uses only pure raster helpers. Link those helpers and their
// font data into the module alongside this code.
use super::{
    Framebuffer, Icon, LIST_X, RIGHT, STRIDE, battery, compact, ink, invert_list_row,
    marquee_offset, measure, percent_label, pitch, symbol,
};
use crate::battery::{Battery, Supply};

use super::super::{FIXED_VOLUME, SETTINGS};

// Ordinary setting IDs are indexes into the shared menu table.
pub(super) const WHEEL: u8 = SETTINGS.len() as u8;
pub(super) const DISPLAY: u8 = WHEEL + 1;
pub(super) const EQUALIZER: u8 = DISPLAY + 1;
pub(super) const REBUILD: u8 = EQUALIZER + 1;

pub(super) const SETTINGS_CARD: u8 = 0;
pub(super) const DISPLAY_CARD: u8 = 1;
pub(super) const TIMER_EDITOR: u8 = 2;
pub(super) const VALUE_EDITOR: u8 = 3;
pub(super) const WHEEL_EDITOR: u8 = 4;

pub(super) const HOLD_BACK: u8 = 1;
pub(super) const HOLD_STOP: u8 = 2;
pub(super) const HOLD_CANCEL: u8 = 3;

/// Build-paired input for the Settings renderer. Capture from the resident UI
/// before rendering. The layout is fixed-width, pointer-free and has no
/// padding. Fields are private because rendering assumes capture's invariants.
/// This is an in-memory contract for a matching build.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct SettingsSnapshot {
    pub(super) marquee_step: u32,
    pub(super) eq_name: [u8; 32],
    pub(super) eq_name_len: u8,
    pub(super) page: u8,
    pub(super) item: u8,
    pub(super) selected: u8,
    pub(super) count: u8,
    pub(super) value: u8,
    pub(super) committed: u8,
    pub(super) badge: u8,
    pub(super) nano: u8,
    pub(super) hold_step: u8,
    pub(super) hold_action: u8,
    pub(super) reserved: u8,
}

const _: () = assert!(core::mem::size_of::<SettingsSnapshot>() == 48);

pub(super) fn labels<'a>(
    item: u8,
    value: u8,
    name: &'a [u8],
    buffer: &'a mut [u8],
) -> (&'static [u8], &'a [u8], Icon) {
    match item {
        WHEEL => (
            b"WHEEL POSITION",
            if value == 0 { b"LEFT" } else { b"RIGHT" },
            Icon::Sliders,
        ),
        DISPLAY => (b"DISPLAY", b"WHEEL POSITION", Icon::Sliders),
        EQUALIZER => (
            b"EQUALIZER",
            if value != 0 { name } else { b"EQ OFF" },
            Icon::Sliders,
        ),
        REBUILD => (
            b"REBUILD LIBRARY",
            if value != 0 {
                b"REQUEST ACCEPTED"
            } else {
                b"SCAN SD CARD"
            },
            Icon::Note,
        ),
        item => {
            let (title, values) = SETTINGS[usize::from(item)];
            let icon = match item {
                0 | 1 => Icon::Sliders,
                2 => Icon::Note,
                _ => Icon::Volume,
            };
            let label = if usize::from(item) == FIXED_VOLUME {
                percent_label(value, buffer)
            } else {
                values[usize::from(value)]
            };
            (title, label, icon)
        }
    }
}

impl SettingsSnapshot {
    /// Replace the framebuffer and synchronously call service at the same
    /// raster checkpoints as the resident Settings path. Includes the visible
    /// wheel-hold preview. The renderer retains neither argument.
    pub fn render(&self, frame: &mut Framebuffer, service: &mut dyn FnMut()) {
        frame.bytes.fill(0);
        let mut buffer = [0; 4];
        let (title, subtitle, icon) = labels(
            self.item,
            self.value,
            &self.eq_name[..usize::from(self.eq_name_len)],
            &mut buffer,
        );
        match self.page {
            SETTINGS_CARD | DISPLAY_CARD => {
                let area: &[u8] = if self.page == DISPLAY_CARD {
                    b"DISPLAY"
                } else {
                    b"SETTINGS"
                };
                self.heading(frame, area, b"", Some((self.selected, self.count)), service);
                service();
                symbol(frame, 3, 12, icon, 2);
                service();
                if self.nano != 0 {
                    let step = self.marquee_step as usize;
                    card_marquee(
                        frame,
                        title,
                        (9, 2, 94),
                        step,
                        self.page != SETTINGS_CARD,
                        service,
                    );
                    service();
                    card_marquee(frame, subtitle, (24, 1, 91), step, true, service);
                } else {
                    if measure(title, true) * 2 <= 94 {
                        ink(frame, 24, 9, title, true, 2);
                    } else {
                        ink(frame, 24, 11, title, false, 1);
                    }
                    service();
                    compact(frame, 24, 24, subtitle, 91, true);
                }
                symbol(frame, 121, 16, Icon::Open, 1);
            }
            TIMER_EDITOR => {
                let values = SETTINGS[usize::from(self.item)].1;
                self.heading(
                    frame,
                    title,
                    b"",
                    Some((self.value, values.len() as u8)),
                    service,
                );
                timer_rows(
                    frame,
                    values,
                    self.value.into(),
                    self.committed.into(),
                    service,
                );
            }
            _ => {
                self.heading(frame, title, b"EDIT", None, &mut || {});
                service();
                symbol(frame, 2, 12, Icon::Sliders, 2);
                service();
                compact(frame, 22, 10, subtitle, 105, false);
                service();
            }
        }
        if self.hold_step != 0 {
            let label: &[u8] = match self.hold_action {
                HOLD_STOP => b"STOP",
                HOLD_CANCEL => b"CANCEL",
                _ => b"BACK",
            };
            super::draw_hold_preview(
                frame,
                self.hold_step,
                label,
                |frame| self.header_right(frame),
                service,
            );
        }
    }

    fn header_right(&self, frame: &mut Framebuffer) -> usize {
        let (supply, level) = match self.badge {
            0 => return RIGHT,
            1 => (Supply::Usb, None),
            2 => (Supply::Battery, None),
            bars => (Supply::Battery, Some(bars - 3)),
        };
        battery::badge(
            frame,
            Battery {
                supply,
                level,
                low: false,
                percent: None,
            },
        );
        battery::BADGE_X - 3
    }

    fn heading(
        &self,
        frame: &mut Framebuffer,
        title: &[u8],
        side: &[u8],
        dots: Option<(u8, u8)>,
        service: &mut dyn FnMut(),
    ) {
        let mut end = self.header_right(frame);
        if let Some((selected, count)) = dots {
            end -= usize::from(count) * 6 - 1;
            for i in 0..count {
                let x = end + usize::from(i) * 6;
                if i == selected {
                    frame.fill(x, 0, 5, 5, true);
                } else {
                    frame.fill(x + 1, 2, 3, 1, true);
                }
            }
        } else {
            end = end.saturating_sub(measure(side, true));
            ink(frame, end, 0, side, true, 1);
        }
        service();
        let gap = if matches!(self.page, TIMER_EDITOR | VALUE_EDITOR) {
            3
        } else {
            12
        };
        let after = compact(frame, 2, 0, title, end.saturating_sub(2 + gap), true);
        service();
        if end > after + 10 {
            frame.fill(after + 3, 2, end - after - 7, 1, true);
        }
    }
}

pub(super) fn timer_rows(
    frame: &mut Framebuffer,
    values: &[&[u8]],
    cursor: usize,
    committed: usize,
    service: &mut dyn FnMut(),
) {
    // Keep the cursor centered except at either end of the list.
    let first = cursor.saturating_sub(1).min(values.len() - 3);
    let mut y = 7;
    for (index, value) in values.iter().enumerate().skip(first).take(3) {
        let focused = index == cursor;
        let top = y + usize::from(focused);
        let mark = if index == committed {
            [127, 65, 67, 85, 73, 65, 127]
        } else {
            [127, 65, 65, 65, 65, 65, 127]
        };
        frame.icon(2, top, 7, &mark);
        ink(frame, LIST_X, top, value, false, 1);
        service();
        if focused {
            invert_list_row(frame, y, service);
        }
        y += if focused { 10 } else { 8 };
    }
}

// Settings cards have a byte caption and no song metadata. Use the same
// font and scroll offset as the resident card and clip only the edge glyphs.
fn card_marquee(
    frame: &mut Framebuffer,
    label: &[u8],
    (y, scale, width): (usize, usize, usize),
    step: usize,
    ellipsis: bool,
    service: &mut dyn FnMut(),
) {
    const LEFT: usize = 24;
    const ELLIPSIS: u8 = 0x80;
    let tail = (measure(label, true) * scale).saturating_sub(width);
    let offset = marquee_offset(step, tail);
    let right = LEFT + width;
    let reserve = if ellipsis {
        pitch(ELLIPSIS, true) * scale
    } else {
        0
    };
    let mut x = LEFT as isize - offset.unwrap_or(0) as isize;
    for (i, &glyph) in label.iter().enumerate() {
        let next = x + (pitch(glyph, true) * scale) as isize;
        if x >= right as isize {
            break;
        }
        let glyph_right = next - scale as isize;
        if tail != 0 && offset.is_none() && glyph_right as usize + reserve > right {
            if ellipsis {
                ink(frame, x as usize, y, &[ELLIPSIS], true, scale);
            }
            break;
        }
        if glyph_right > LEFT as isize {
            let x = x as usize;
            if x >= LEFT && glyph_right <= right as isize {
                ink(frame, x, y, &[glyph], true, scale);
            } else {
                // Both card edges leave room for a whole small glyph. Restore
                // the bits outside the clip after using the common rasterizer.
                let (byte, mask) = if x < LEFT {
                    (LEFT / 8 - 2, u16::MAX)
                } else {
                    (right / 8, u16::MAX >> (right % 8))
                };
                let mut saved = [0; 10];
                for (row, bits) in saved[..5 * scale].iter_mut().enumerate() {
                    let start = (y + row) * STRIDE + byte;
                    *bits = u16::from_be_bytes([frame.bytes[start], frame.bytes[start + 1]]);
                }
                ink(frame, x, y, &[glyph], true, scale);
                for (row, bits) in saved[..5 * scale].iter().enumerate() {
                    let start = (y + row) * STRIDE + byte;
                    let drawn = u16::from_be_bytes([frame.bytes[start], frame.bytes[start + 1]]);
                    frame.bytes[start..start + 2]
                        .copy_from_slice(&((drawn & !mask) | (bits & mask)).to_be_bytes());
                }
            }
        }
        if i.is_multiple_of(2) {
            service();
        }
        x = next;
    }
}
