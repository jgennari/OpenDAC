use super::{Directory, Framebuffer, STRIDE, Ui, WIDTH, heading};

// Preserve the seven rows a hold preview may replace. The rest of the
// published frame is already retained by both device render paths.
const HEADER: usize = STRIDE * 7;

pub struct ReadFeedback {
    original: [u8; HEADER],
    elapsed: Option<u32>,
    line: (usize, usize),
}

impl Default for ReadFeedback {
    fn default() -> Self {
        Self {
            original: [0; HEADER],
            elapsed: None,
            line: (0, 0),
        }
    }
}

fn phase(ms: u32) -> u32 {
    match ms {
        0..250 => 0,
        250..1500 => 1 + (ms - 250) / 100,
        _ => 14,
    }
}

impl ReadFeedback {
    pub fn tick(&mut self, ms: u32) -> bool {
        let Some(old) = self.elapsed else {
            return false;
        };
        let next = old.saturating_add(ms);
        self.elapsed = Some(next);
        phase(old) != phase(next)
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
            self.elapsed = None;
            return false;
        }
        if self.elapsed.is_none() {
            self.original.copy_from_slice(&frame.bytes[..HEADER]);
            self.line = divider(frame);
        }
        frame.bytes[..HEADER].copy_from_slice(&self.original);
        let (left, width) = self.line;
        match phase(*self.elapsed.get_or_insert(0)) {
            _ if failed => {
                frame.bytes[..HEADER].fill(0);
                let action: &[u8] = if ui.music_playing_index().is_some() {
                    b"HOLD BACK"
                } else {
                    b"CLICK RETRY"
                };
                heading(frame, b"SD ERROR", action, None, None, None);
                self.elapsed = Some(0);
            }
            0 => (),
            14 => {
                frame.bytes[..HEADER].fill(0);
                heading(frame, b"READING SD", b"", None, None, None);
            }
            step if width >= 6 => {
                let size = 12.min(width / 2);
                let x = left + (step as usize - 1) % 10 * (width - size) / 9;
                frame.fill(x, 1, size, 3, true);
            }
            _ => (),
        }
        ui.render_hold_preview(frame);
        true
    }
}

// The title, pager and playing marker have variable widths. Locate the
// longest uninterrupted rule in the actual published heading.
fn divider(frame: &Framebuffer) -> (usize, usize) {
    let mut best = (0, 0);
    let mut start = 0;
    for x in 0..WIDTH {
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
    heading(&mut frame, b"ALBUMS", b"02/04", None, None, None);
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
    assert!(feedback.tick(1150));
    feedback.retain(&ui, &mut frame, true);
    let mut expected = original.clone();
    expected.bytes[..HEADER].fill(0);
    heading(&mut expected, b"READING SD", b"", None, None, None);
    assert_eq!(frame, expected);
    assert!(!feedback.tick(5000));
    assert!(!feedback.retain(&ui, &mut frame, false));
    assert!(feedback.retain(&ui, &mut frame, true));
    assert_eq!(frame, expected);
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
    ui.set_card_status(Directory::Unreadable);
    assert!(feedback.retain(&ui, &mut frame, false));
    assert_eq!(frame.changed_pages(&home), 1);
    ui.input(Event::Back);
    assert!(!feedback.retain(&ui, &mut frame, false));
}
