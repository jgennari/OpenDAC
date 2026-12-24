use super::{Framebuffer, Icon, Ui, compact, decimal, ink, measure, symbol};
use crate::battery::{Battery, Supply};

pub(super) const BADGE_X: usize = 110;
const BOLT: [u16; 7] = [2, 6, 12, 31, 6, 12, 8];
const CHECK: [u16; 5] = [1, 2, 4, 72, 48];

fn bars(battery: Battery) -> Option<u8> {
    match battery.supply {
        Supply::Usb => None,
        Supply::Full => Some(4),
        _ if battery.low => Some(1),
        _ => battery.level,
    }
}

#[derive(PartialEq)]
enum Badge {
    Outline(Option<u8>),
    Charging,
}

impl From<Battery> for Badge {
    fn from(battery: Battery) -> Self {
        match battery.supply {
            Supply::Charging => Self::Charging,
            Supply::Usb => Self::Outline(Some(0)),
            _ => Self::Outline(bars(battery)),
        }
    }
}

pub(in crate::ui) fn badge_changed(previous: Option<Battery>, battery: Battery) -> bool {
    previous.map(Badge::from) != Some(Badge::from(battery))
}

pub(super) fn badge(frame: &mut Framebuffer, battery: Battery) {
    match Badge::from(battery) {
        Badge::Charging => {
            frame.fill(BADGE_X, 0, 15, 7, true);
            frame.fill(BADGE_X + 15, 2, 1, 3, true);
            for (row, (x, width)) in [(7, 2), (6, 2), (5, 5), (7, 2), (6, 2)]
                .into_iter()
                .enumerate()
            {
                frame.fill(BADGE_X + x, 1 + row, width, 1, false);
            }
        }
        Badge::Outline(level) => {
            outline(frame, (BADGE_X, 0), (15, 7), 1, (2, 3));
            if let Some(bars) = level {
                for i in 0..usize::from(bars) {
                    frame.fill(BADGE_X + 2 + i * 3, 2, 2, 3, true);
                }
            } else {
                ink(frame, BADGE_X + 5, 1, b"?", true, 1);
            }
        }
    }
}

pub(super) fn home_heading(
    frame: &mut Framebuffer,
    ui: &Ui,
    battery: Battery,
    service: &mut dyn FnMut(),
) {
    let after = ink(frame, 2, 0, b"OPENDAC", true, 1);
    let count = ui.home_len();
    let first = BADGE_X - (count * 6 + 1);
    frame.fill(after + 2, 2, first - after - 6, 1, true);
    for i in 0..count {
        let x = first + 6 * i;
        if i == ui.home_index {
            frame.fill(x, 0, 5, 5, true);
        } else {
            frame.fill(x, 2, 3, 1, true);
        }
    }
    service();
    badge(frame, battery);
}

pub(super) fn list_heading(
    frame: &mut Framebuffer,
    battery: Battery,
    title: &[u8],
    counter: &[u8],
    (marker, progress): (Option<Icon>, Option<(u32, u32)>),
    service: &mut dyn FnMut(),
) {
    let mut x = 2;
    if let Some(marker) = marker {
        symbol(frame, x, 0, marker, 1);
        x = 13;
    }
    let counter_width = measure(counter, true);
    let right = BADGE_X - 3 - counter_width;
    ink(frame, right, 0, counter, true, 1);
    service();
    let left = compact(frame, x, 0, title, right - x - 6, true) + 4;
    if right > left + 6 {
        let width = right - left - 6;
        frame.fill(left, 2, width, 1, true);
        if width >= 4
            && let Some((elapsed, total)) = progress
            && total != 0
        {
            let offset = super::super::music::progress_pixels(elapsed, total, width - 2);
            frame.fill(left, 1, offset, 3, true);
            frame.fill(left + offset, 1, 2.min(width - offset), 3, true);
            frame.fill((left + offset + 1).min(left + width - 1), 0, 1, 5, true);
        }
    }
    service();
    badge(frame, battery);
}

fn outline(
    frame: &mut Framebuffer,
    (x, y): (usize, usize),
    (width, height): (usize, usize),
    line: usize,
    (terminal_y, terminal_height): (usize, usize),
) {
    frame.fill(x, y, width, line, true);
    frame.fill(x, y + height - line, width, line, true);
    frame.fill(x, y + line, line, height - 2 * line, true);
    frame.fill(x + width - line, y + line, line, height - 2 * line, true);
    frame.fill(
        x + width,
        y + terminal_y,
        if line == 1 { 1 } else { 3 },
        terminal_height,
        true,
    );
}

fn percent_label(percent: u8, buffer: &mut [u8; 4]) -> &[u8] {
    buffer[3] = b'%';
    let n = decimal(u32::from(percent), &mut buffer[..3]).len();
    &buffer[3 - n..]
}

pub(super) fn low_warning(frame: &mut Framebuffer, percent: Option<u8>) {
    frame.icon(2, 9, 7, &[8, 20, 20, 42, 34, 73, 127]);
    ink(frame, 13, 10, b"LOW BATTERY", true, 1);
    if let Some(percent) = percent {
        let mut digits = [0; 4];
        let label = percent_label(percent, &mut digits);
        ink(frame, 126 - measure(label, true), 10, label, true, 1);
    }
}
