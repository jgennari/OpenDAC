//! Standalone EQ renderer with local drawing code and no player imports.

mod paint;
mod small_font;

pub(super) use paint::pitch;
use paint::{Canvas, ELLIPSIS, measure};

/// Immutable, build-paired display input for one EQ frame. All data is
/// inline. The layout supports same-build handoff and is private and unversioned.
#[repr(C)]
pub struct EqSnapshot {
    pub(super) body: Body,
    pub(super) title: Caption,
    pub(super) status: Text<4>,
    pub(super) inspector: Text<2>,
    pub(super) dirty: bool,
    pub(super) busy: bool,
}

const _: () = assert!(core::mem::size_of::<EqSnapshot>() < 256);

#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct Text<const N: usize> {
    len: u8,
    bytes: [u8; N],
}

impl<const N: usize> Text<N> {
    pub fn new(text: &[u8]) -> Self {
        Self::parts(&[text])
    }

    fn parts(parts: &[&[u8]]) -> Self {
        let mut bytes = [0; N];
        let mut len = 0;
        for part in parts {
            bytes[len..len + part.len()].copy_from_slice(part);
            len += part.len();
        }
        Self {
            len: len as u8,
            bytes,
        }
    }

    pub fn get(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

// At least three pixels of advance per glyph within the 124-pixel limit.
pub(super) type Caption = Text<41>;

impl Caption {
    pub fn compact(text: &[u8], width: usize) -> Self {
        if measure(text) <= width {
            return Self::new(text);
        }
        if width < 5 {
            return Self::new(b"");
        }
        let mut end = text.len();
        let mut used = 0;
        while end > 0 {
            let next = used + pitch(text[end - 1]);
            if (next - 1) * 100 >= width * 37 {
                break;
            }
            used = next;
            end -= 1;
        }
        used += pitch(ELLIPSIS);
        let mut start = 0;
        while start < end && used + pitch(text[start]) <= width + 1 {
            used += pitch(text[start]);
            start += 1;
        }
        while start > 0 && text[start - 1] == b' ' {
            start -= 1;
        }
        while end < text.len() && text[end] == b' ' {
            end += 1;
        }
        Self::parts(&[&text[..start], &[ELLIPSIS], &text[end..]])
    }
}

pub(super) fn title_width(inspector: &[u8], status: &[u8]) -> usize {
    (126 - measure(status)).saturating_sub(title_start(inspector) + 4)
}

fn title_start(inspector: &[u8]) -> usize {
    if inspector.is_empty() {
        2
    } else {
        6 + measure(inspector)
    }
}

#[repr(C, u8)]
pub(super) enum Body {
    Saving,
    Overview {
        curve: Curve,
        action: Caption,
        trim: Text<8>,
        hint: bool,
    },
    Graph {
        curve: Curve,
        footer: GraphFooter,
    },
    Bands {
        rows: [BandRow; 3],
        selected: u8,
    },
    Menu {
        rows: [Text<22>; 3],
        count: u8,
        selected: u8,
        star_y: u8,
        star_small: bool,
    },
    Number {
        value: Text<10>,
        preview: bool,
    },
    Presets {
        rows: [PresetRow; 3],
        count: u8,
        selected: u8,
    },
    Compare {
        enabled: bool,
        focus: u8,
    },
    Name {
        name: Caption,
        choice: Text<4>,
    },
    Details {
        name: Caption,
        path: Caption,
        volume: Text<4>,
        filters: Text<3>,
        trim: Text<8>,
    },
    EmptyDetails,
    Error {
        reason: Caption,
        line: Text<5>,
        retry: bool,
    },
}

#[repr(C)]
pub(super) struct BandRow {
    pub number: Text<2>,
    pub kind: Text<10>,
    pub hz: Text<5>,
    pub gain: Text<8>,
}

impl BandRow {
    fn draw(&self, c: &mut Canvas<'_>, y: usize) {
        c.ink(2, y, self.number.get(), 1);
        c.ink(20, y, self.kind.get(), 1);
        c.ink(71, y, self.hz.get(), 1);
        let gain = self.gain.get();
        c.ink(125 - measure(gain), y, gain, 1);
    }
}

#[repr(C, u8)]
pub(super) enum GraphFooter {
    Range(Text<11>),
    Band(BandRow),
}

#[repr(C, u8)]
pub(super) enum PresetRow {
    Empty,
    New,
    Rescan {
        files: Text<5>,
        rejected: Text<5>,
    },
    Named {
        badge: Text<1>,
        name: Text<32>,
        volume: Text<4>,
    },
}

/// Low five bits hold absolute Y, with the high bit marking a clipping tick.
#[repr(C)]
pub(super) struct Curve {
    pub points: [u8; 124],
    pub present: bool,
    pub marker_x: u8,
    pub marker_y: u8,
    pub marker_dot: bool,
}

impl Curve {
    fn draw(&self, c: &mut Canvas<'_>, expanded: bool, service: &mut dyn FnMut()) {
        let (top, middle, bottom) = if expanded { (7, 16, 25) } else { (8, 15, 22) };
        for x in (2..126).step_by(4) {
            c.pixel(x, middle, true);
        }
        if !self.present {
            return;
        }
        let mut previous = usize::from(self.points[0] & 31);
        for (index, &point) in self.points.iter().enumerate() {
            let x = index + 2;
            let y = usize::from(point & 31);
            c.fill(x, y.min(previous), 1, 1 + y.abs_diff(previous), true);
            if point & 0x80 != 0 {
                c.pixel(x, if y == top { top + 1 } else { bottom - 1 }, true);
            }
            previous = y;
            if index % 16 == 0 {
                service();
            }
        }
        if expanded {
            let x = usize::from(self.marker_x).clamp(4, 123) - 2;
            let y = usize::from(self.marker_y).clamp(top + 2, bottom - 2) - 2;
            c.fill(x, y, 5, 5, true);
            c.fill(x + 1, y + 1, 3, 3, false);
            if self.marker_dot {
                c.pixel(x + 2, y + 2, true);
            }
        }
    }
}

impl EqSnapshot {
    /// Clear and paint a complete EQ panel into a 128 × 32 MSB-first row
    /// buffer. Service is synchronous at the resident renderer boundaries.
    pub fn render_packed(&self, bytes: &mut [u8; 512], service: &mut dyn FnMut()) {
        bytes.fill(0);
        let mut c = Canvas(bytes);
        let inspector = self.inspector.get();
        let status = self.status.get();
        let chip = 126 - measure(status);
        c.ink(2, 0, inspector, 1);
        c.ink(title_start(inspector), 0, self.title.get(), 1);
        c.ink(chip, 0, status, 1);
        c.header_chip(chip - 2);
        if self.dirty {
            c.ink(chip - 8, 0, b"*", 1);
        }
        service();

        match &self.body {
            Body::Saving => {
                c.ink(2, 9, b"SAVING TO INTERNAL", 1);
                c.ink(2, 25, b"BACK TO CANCEL", 1);
                return;
            }
            Body::Overview {
                curve,
                action,
                trim,
                hint,
            } => {
                curve.draw(&mut c, false, service);
                c.ink(2, 25, action.get(), 1);
                let trim = trim.get();
                c.ink(126 - measure(trim), 25, trim, 1);
                if !hint {
                    c.ink(79, 25, b"PRE", 1);
                }
                c.invert(24, 8);
            }
            Body::Graph { curve, footer } => {
                curve.draw(&mut c, true, service);
                match footer {
                    GraphFooter::Range(text) => c.marked(25, text.get(), true),
                    GraphFooter::Band(row) => row.draw(&mut c, 27),
                }
            }
            Body::Bands { rows, selected } => {
                for (line, row) in rows.iter().enumerate() {
                    let y = 8 + line * 8;
                    row.draw(&mut c, y + 1);
                    if line == usize::from(*selected) {
                        c.invert(y, 7);
                    }
                    service();
                }
            }
            Body::Menu {
                rows,
                count,
                selected,
                star_y,
                star_small,
            } => {
                for (line, row) in rows[..usize::from(*count)].iter().enumerate() {
                    c.marked(8 + line * 8, row.get(), line == usize::from(*selected));
                    service();
                }
                if *star_y != 0 {
                    let y = usize::from(*star_y);
                    // The kind picker uses the body glyph when the value is unchanged.
                    if *star_small {
                        c.ink(116, y, b"*", 1);
                    } else {
                        c.body_star(116, y);
                    }
                }
            }
            Body::Number { value, preview } => {
                let value = value.get();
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
                count,
                selected,
            } => {
                for (line, row) in rows[..usize::from(*count)].iter().enumerate() {
                    let y = 9 + line * 8;
                    match row {
                        PresetRow::Empty => (),
                        PresetRow::New => {
                            c.ink(2, y, b"NEW", 1);
                        }
                        PresetRow::Rescan { files, rejected } => {
                            c.ink(2, y, b"RESCAN", 1);
                            let x = c.ink(45, y, files.get(), 1);
                            let x = c.ink(x + 2, y, b"FILES", 1);
                            let x = c.ink(x + 5, y, rejected.get(), 1);
                            c.ink(x + 2, y, b"BAD", 1);
                        }
                        PresetRow::Named {
                            badge,
                            name,
                            volume,
                        } => {
                            c.ink(2, y, badge.get(), 1);
                            c.ink(15, y, name.get(), 1);
                            c.ink(103, y, volume.get(), 1);
                        }
                    }
                    if line == usize::from(*selected) {
                        c.invert(y - 1, 7);
                    }
                    service();
                }
            }
            Body::Compare { enabled, focus } => {
                c.marked(8, b"DRY", *focus == 0);
                c.marked(
                    16,
                    if *enabled {
                        b"WET"
                    } else {
                        b"WET / ENABLE FIRST"
                    },
                    *focus == 1,
                );
                c.ink(2, 25, b"PREV DRY / NEXT WET", 1);
            }
            Body::Name { name, choice } => {
                c.ink(2, 9, name.get(), 1);
                c.marked(16, choice.get(), true);
                c.ink(2, 25, b"PREV ERASE / NEXT DONE", 1);
            }
            Body::Details {
                name,
                path,
                volume,
                filters,
                trim,
            } => {
                c.ink(2, 9, name.get(), 1);
                c.ink(2, 17, path.get(), 1);
                let x = c.ink(2, 25, volume.get(), 1) + 4;
                let x = c.ink(x, 25, filters.get(), 1);
                let x = c.ink(x + 2, 25, b"FILTERS PRE", 1);
                c.ink(x + 2, 25, trim.get(), 1);
            }
            Body::EmptyDetails => (),
            Body::Error {
                reason,
                line,
                retry,
            } => {
                c.ink(2, 9, reason.get(), 1);
                if !line.get().is_empty() {
                    c.ink(2, 17, b"LINE", 1);
                    c.ink(27, 17, line.get(), 1);
                }
                c.marked(24, if *retry { b"RETRY" } else { b"BACK" }, true);
            }
        }
        if self.busy {
            for (x, y) in [(1, 30), (2, 31), (3, 30)] {
                c.pixel(x, y, true);
            }
        }
        service();
    }
}
