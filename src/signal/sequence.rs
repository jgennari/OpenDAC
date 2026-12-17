//! Shared Bench Test schedule.

use crate::{SAMPLE_RATE, signal::Signal};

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
