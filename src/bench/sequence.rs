//! Shared Bench Test schedule and silent OLED preview.

use super::local::text;
use crate::{SAMPLE_RATE, signal::Signal, ui::Framebuffer};

const FRAMES_PER_MS: u32 = SAMPLE_RATE / 1000;

pub(crate) struct Stage {
    pub signal: Signal,
    pub frames: u32,
    pub label: &'static [u8],
}

impl Stage {
    const fn new(signal: Signal, millis: u32, label: &'static [u8]) -> Self {
        Self {
            signal,
            frames: millis * FRAMES_PER_MS,
            label,
        }
    }
}

use Signal::*;

// Keep the stereo checks at one second and the sweeps at ten seconds each.
pub(crate) const STAGES: &[Stage] = &[
    Stage::new(Left, 1000, b"LEFT"),
    Stage::new(Right, 1000, b"RIGHT"),
    Stage::new(InPhase, 1000, b"IN PHASE"),
    Stage::new(AntiPhase, 1000, b"INVERT R"),
    Stage::new(Sine(1000), 750, b"SINE 1K"),
    Stage::new(Square(440), 750, b"SQUARE"),
    Stage::new(Triangle(440), 750, b"TRIANGLE"),
    Stage::new(Saw(440), 750, b"SAW"),
    Stage::new(White, 750, b"WHITE"),
    Stage::new(Pink, 750, b"PINK"),
    Stage::new(Brown, 750, b"BROWN"),
    Stage::new(Sine(440), 750, b"NOTE A4"),
    Stage::new(Linear, 10_000, b"LIN SWEEP"),
    Stage::new(Log, 10_000, b"LOG SWEEP"),
];

// The preview only needs cumulative end times and labels. Build the smaller
// table at compile time so drawing it does not reference the PCM stage data.
const DISPLAY_STAGES: [(u32, &[u8]); STAGES.len()] = {
    let mut stages = [(0, b"" as &[u8]); STAGES.len()];
    let mut end_ms = 0;
    let mut i = 0;
    while i < STAGES.len() {
        end_ms += STAGES[i].frames / FRAMES_PER_MS;
        stages[i] = (end_ms, STAGES[i].label);
        i += 1;
    }
    stages
};

/// Total duration of the Bench Test in milliseconds.
pub const DURATION_MS: u32 = DISPLAY_STAGES[STAGES.len() - 1].0;

const _: () = assert!(STAGES.len() < 100 && DURATION_MS / 1000 < 100);

pub(crate) fn stage_at(elapsed_ms: u32) -> Option<(usize, &'static [u8])> {
    DISPLAY_STAGES
        .iter()
        .enumerate()
        .find_map(|(index, &(end_ms, label))| (elapsed_ms < end_ms).then_some((index + 1, label)))
}

/// Draw the Bench Test timeline in the shared OLED and Live framebuffer.
pub fn render(frame: &mut Framebuffer, elapsed_ms: u32) {
    let elapsed_ms = elapsed_ms.min(DURATION_MS);
    let (stage, label) = stage_at(elapsed_ms).unwrap_or((STAGES.len(), b"COMPLETE"));

    *frame = Framebuffer::default();
    text(frame, 2, 0, b"BENCH TEST");
    let [a, b, slash, c, d] = counter(elapsed_ms / 1000, DURATION_MS / 1000);
    text(frame, 92, 0, &[a, b, slash, c, d, b'S']);
    text(frame, 2, 10, label);
    text(frame, 98, 10, &counter(stage as u32, STAGES.len() as u32));
    text(frame, 2, 19, b"SILENT PREVIEW");

    let fill_end = 3 + (elapsed_ms * 122 / DURATION_MS) as usize;
    for x in 2..126 {
        frame.set(x, 27, true);
        frame.set(x, 31, true);
        if x < fill_end || x == 125 {
            for y in 28..31 {
                frame.set(x, y, true);
            }
        }
    }
}

fn counter(value: u32, total: u32) -> [u8; 5] {
    [
        b'0' + (value / 10) as u8,
        b'0' + (value % 10) as u8,
        b'/',
        b'0' + (total / 10) as u8,
        b'0' + (total % 10) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_row(frame: &Framebuffer, y: usize, left: &[u8], x: usize, right: &[u8]) {
        let mut expected = Framebuffer::default();
        text(&mut expected, 2, y, left);
        text(&mut expected, x, y, right);
        for row in y..y + 7 {
            for column in 0..128 {
                assert_eq!(frame.pixel(column, row), expected.pixel(column, row));
            }
        }
    }

    #[test]
    fn preview_tracks_every_pcm_stage_at_its_boundaries() {
        let mut frame = Framebuffer::hello();
        let mut start_ms = 0;
        for (index, stage) in STAGES.iter().enumerate() {
            let end_ms = start_ms + stage.frames / FRAMES_PER_MS;
            for elapsed_ms in [start_ms, end_ms - 1] {
                render(&mut frame, elapsed_ms);
                let stage_number = index + 1;
                let count = [
                    b'0' + (stage_number / 10) as u8,
                    b'0' + (stage_number % 10) as u8,
                    b'/',
                    b'1',
                    b'4',
                ];
                assert_row(&frame, 10, stage.label, 98, &count);
            }
            start_ms = end_ms;
        }
        assert_eq!(start_ms, DURATION_MS);
        assert_eq!(DURATION_MS, 30_000);
    }

    #[test]
    fn preview_shows_elapsed_time_and_progress_then_clamps_at_completion() {
        let mut frame = Framebuffer::default();
        for (elapsed_ms, timer, fill) in [
            (0, b"00/30S", 0),
            (15_000, b"15/30S", 61),
            (29_999, b"29/30S", 121),
            (30_000, b"30/30S", 122),
        ] {
            render(&mut frame, elapsed_ms);
            assert_row(&frame, 0, b"BENCH TEST", 92, timer);
            assert_row(&frame, 19, b"SILENT PREVIEW", 0, b"");
            for x in 3..125 {
                assert_eq!(frame.pixel(x, 29), x < 3 + fill);
            }
        }
        assert_row(&frame, 10, b"COMPLETE", 98, b"14/14");
        let complete = frame.clone();
        render(&mut frame, u32::MAX);
        assert_eq!(frame, complete);
    }
}
