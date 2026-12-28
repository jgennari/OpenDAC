use super::{Directory, Framebuffer, STRIDE, Ui, WIDTH, battery, heading};

// Preserve the seven rows a hold preview may replace. The rest of the
// published frame is already retained by both device render paths.
const HEADER: usize = STRIDE * 7;
const READING_MS: u32 = 1500;

pub struct ReadFeedback {
    original: [u8; HEADER],
    header_saved: bool,
    elapsed: Option<u32>,
    line: (usize, usize),
}

impl Default for ReadFeedback {
    fn default() -> Self {
        Self {
            original: [0; HEADER],
            header_saved: false,
            elapsed: None,
            line: (0, 0),
        }
    }
}

fn phase(ms: u32) -> u32 {
    match ms {
        0..250 => 0,
        _ => 1 + (ms - 250) / 100,
    }
}

impl ReadFeedback {
    pub fn tick(&mut self, ms: u32) -> bool {
        let Some(old) = self.elapsed else {
            return false;
        };
        let next = old.saturating_add(ms);
        self.elapsed = Some(next);
        phase(old) != phase(next) || (old < READING_MS && next >= READING_MS)
    }

    /// Save the unobscured header once, even if multiple hold steps are drawn.
    /// An active read already owns the saved header.
    pub fn remember_preview(&mut self, frame: &Framebuffer) {
        if !self.header_saved {
            self.original.copy_from_slice(&frame.bytes[..HEADER]);
            self.header_saved = true;
        }
    }

    /// Return true when the destination must wait for a later render.
    pub fn retain(&mut self, ui: &Ui, frame: &mut Framebuffer, pending: bool) -> bool {
        let mounting = ui.music_open()
            && ui
                .music
                .standalone
                .as_ref()
                .is_some_and(|b| b.card == Directory::Reading);
        let failed = self.elapsed.is_some()
            && ui.music_open()
            && !ui.music_now_playing()
            && ui.music.directory == Directory::Unreadable
            && (ui.music_list_open()
                || ui
                    .music
                    .standalone
                    .as_ref()
                    .is_some_and(|b| b.card == Directory::Unreadable));
        if !(pending || mounting || failed) || ui.asleep() {
            if ui.hold_preview_step() != 0 {
                self.remember_preview(frame);
            } else {
                self.header_saved = false;
            }
            self.elapsed = None;
            return false;
        }
        self.remember_preview(frame);
        frame.bytes[..HEADER].copy_from_slice(&self.original);
        if self.elapsed.is_none() {
            self.line = divider(frame, ui);
        }
        let elapsed = *self.elapsed.get_or_insert(0);
        if failed {
            frame.bytes[..HEADER].fill(0);
            let action: &[u8] = if ui.music_playing_index().is_some() {
                b""
            } else {
                b"CLICK RETRY"
            };
            heading(frame, ui, b"SD ERROR", action);
            self.elapsed = Some(0);
        } else {
            let (left, width) = if elapsed >= READING_MS {
                frame.bytes[..HEADER].fill(0);
                heading(frame, ui, b"READING SD", b"");
                divider(frame, ui)
            } else {
                // The saved header may predate a supply change.
                if let Some(state) = ui.battery {
                    frame.fill(battery::BADGE_X, 0, 16, 7, false);
                    battery::badge(frame, state);
                }
                self.line
            };
            let step = phase(elapsed);
            if step != 0 && width >= 6 {
                let size = 12.min(width / 2);
                let x = left + (step as usize - 1) % 10 * (width - size) / 9;
                frame.fill(x, 1, size, 3, true);
            }
        }
        ui.render_hold_preview(frame);
        true
    }
}

// The title, pager and playing marker have variable widths. Locate the
// longest uninterrupted rule in the actual published heading.
fn divider(frame: &Framebuffer, ui: &Ui) -> (usize, usize) {
    let mut best = (0, 0);
    let mut start = 0;
    let end = if ui.battery.is_some() {
        battery::BADGE_X
    } else {
        WIDTH
    };
    for x in 0..end {
        if !frame.pixel(x, 2) {
            start = x + 1;
        } else if x + 1 - start > best.1 {
            best = (start, x + 1 - start);
        }
    }
    best
}

#[test]
fn retained_read_has_bounded_header_updates_and_resets() {
    let mut feedback = ReadFeedback::default();
    let ui = Ui::nano();
    let mut frame = Framebuffer::default();
    heading(&mut frame, &ui, b"ALBUMS", b"02/04");
    frame.fill(0, 15, 128, 9, true);
    let original = frame.clone();
    assert!(feedback.retain(&ui, &mut frame, true));
    assert!(!feedback.tick(249));
    feedback.retain(&ui, &mut frame, true);
    assert_eq!(frame, original);
    assert!(feedback.tick(1));
    feedback.retain(&ui, &mut frame, true);
    assert_eq!(frame.changed_pages(&original), 1);
    let first = frame.clone();
    assert!(feedback.tick(100));
    feedback.retain(&ui, &mut frame, true);
    assert_ne!(first, frame);
    assert!(feedback.tick(1100));
    feedback.retain(&ui, &mut frame, true);
    assert!(!feedback.tick(49));
    assert!(feedback.tick(1));
    feedback.retain(&ui, &mut frame, true);

    let mut heading_only = original.clone();
    heading_only.bytes[..HEADER].fill(0);
    heading(&mut heading_only, &ui, b"READING SD", b"");
    let (left, width) = divider(&heading_only, &ui);
    let mut expected = heading_only.clone();
    expected.fill(left + 2 * (width - 12) / 9, 1, 12, 3, true);
    assert_eq!(frame, expected);
    assert_eq!(frame.changed_pages(&original), 1);

    assert!(!feedback.tick(49));
    assert!(feedback.tick(1));
    feedback.retain(&ui, &mut frame, true);
    expected = heading_only;
    expected.fill(left + 3 * (width - 12) / 9, 1, 12, 3, true);
    assert_eq!(frame, expected);
    assert!(feedback.tick(5000));
    assert!(!feedback.retain(&ui, &mut frame, false));
    assert!(!feedback.tick(5000));
    frame.clone_from(&original);
    assert!(feedback.retain(&ui, &mut frame, true));
    assert_eq!(frame, original);
}

#[test]
fn mount_failure_retains_context_until_back() {
    use super::super::Event;
    let mut ui = Ui::nano();
    ui.enable_music();
    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    let home = frame.clone();
    let mut feedback = ReadFeedback::default();
    ui.input(Event::Select);
    ui.set_card_status(Directory::Reading);
    assert!(feedback.retain(&ui, &mut frame, false));
    assert_eq!(frame, home);
    assert!(feedback.tick(1500));
    assert!(feedback.retain(&ui, &mut frame, false));
    ui.set_card_status(Directory::Unreadable);
    assert!(feedback.retain(&ui, &mut frame, false));
    assert_eq!(frame.changed_pages(&home), 1);
    let error = frame.clone();
    feedback.tick(1500);
    assert!(feedback.retain(&ui, &mut frame, false));
    assert_eq!(frame, error);
    ui.input(Event::Back);
    assert!(!feedback.retain(&ui, &mut frame, false));
}

#[test]
fn retained_header_tracks_supply_changes() {
    use crate::battery::{Battery, Supply};
    let mut ui = Ui::nano();
    let mut feedback = ReadFeedback::default();
    let mut frame = Framebuffer::default();
    for supply in [Supply::Battery, Supply::Charging, Supply::Battery] {
        assert!(ui.set_battery(Battery {
            supply,
            ..Battery::default()
        }));
        let mut expected = Framebuffer::default();
        heading(&mut expected, &ui, b"FILES", b"");
        if feedback.elapsed.is_none() {
            frame = expected.clone();
        }
        assert!(feedback.retain(&ui, &mut frame, true));
        assert_eq!(frame, expected);
    }
}
