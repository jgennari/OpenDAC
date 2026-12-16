//! State and rendering for the 128 × 32 EchoLab OLED.

mod display;

pub use display::Framebuffer;

const MIN_HZ: u32 = 20;
const MAX_HZ: u32 = 20_000;
const PRESETS: [u32; 10] = [20, 50, 100, 250, 440, 1_000, 2_000, 5_000, 10_000, 20_000];
const TIMEOUTS: [u32; 4] = [0, 15_000, 30_000, 60_000];
const EXPORT_FEEDBACK_MS: u32 = 1_800;

// Equal temperament, A4 = 440 Hz. MIDI notes 21–108 (A0–C8), rounded to whole Hz.
const NOTES: [u32; 88] = [
    28, 29, 31, 33, 35, 37, 39, 41, 44, 46, 49, 52, 55, 58, 62, 65, 69, 73, 78, 82, 87, 92, 98,
    104, 110, 117, 123, 131, 139, 147, 156, 165, 175, 185, 196, 208, 220, 233, 247, 262, 277, 294,
    311, 330, 349, 370, 392, 415, 440, 466, 494, 523, 554, 587, 622, 659, 698, 740, 784, 831, 880,
    932, 988, 1047, 1109, 1175, 1245, 1319, 1397, 1480, 1568, 1661, 1760, 1865, 1976, 2093, 2217,
    2349, 2489, 2637, 2794, 2960, 3136, 3322, 3520, 3729, 3951, 4186,
];

/// An input from the wheel or one of the buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Signed wheel detents. Positive values advance the selection or increase the value.
    Rotate(i32),
    Select,
    Back,
    Play,
    Previous,
    Next,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Tone,
    Notes,
    Screen,
}

impl Tool {
    const ALL: [Self; 3] = [Self::Tone, Self::Notes, Self::Screen];

    fn title(self) -> &'static [u8] {
        match self {
            Self::Tone => b"SINE TONE",
            Self::Notes => b"NOTE TO HZ",
            Self::Screen => b"SCREEN TIMEOUT",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Home,
    Tool(Tool),
}

/// The current screen, selected tone and pending WAV export request.
pub struct Ui {
    page: Page,
    home_index: usize,
    hz: u32,
    coarse: bool,
    note_index: usize,
    timeout_index: usize,
    idle_ms: u32,
    asleep: bool,
    pending_export: Option<u32>,
    feedback: Option<bool>,
    feedback_ms: u32,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            page: Page::Home,
            home_index: 0,
            hz: 440,
            coarse: false,
            note_index: nearest_note(440),
            timeout_index: 0,
            idle_ms: 0,
            asleep: false,
            pending_export: None,
            feedback: None,
            feedback_ms: 0,
        }
    }
}

impl Ui {
    /// The selected sine tone frequency, in whole Hz.
    pub fn hz(&self) -> u32 {
        self.hz
    }

    /// Apply one input. The first input after a timeout wakes the screen.
    pub fn input(&mut self, event: Event) {
        if event == Event::Rotate(0) {
            return;
        }

        self.idle_ms = 0;
        if self.asleep {
            self.asleep = false;
            return;
        }

        match event {
            Event::Rotate(detents) => self.rotate(detents),
            Event::Select => self.select(),
            Event::Back => self.page = Page::Home,
            Event::Play => {
                self.pending_export = Some(self.hz);
                self.feedback = None;
            }
            Event::Previous => {
                if let Some(&hz) = PRESETS.iter().rev().find(|&&hz| hz < self.hz) {
                    self.set_hz(hz);
                }
            }
            Event::Next => {
                if let Some(&hz) = PRESETS.iter().find(|&&hz| hz > self.hz) {
                    self.set_hz(hz);
                }
            }
        }
    }

    fn rotate(&mut self, detents: i32) {
        match self.page {
            Page::Home => {
                self.home_index = (self.home_index as i64 + i64::from(detents))
                    .rem_euclid(Tool::ALL.len() as i64) as usize;
            }
            Page::Tool(Tool::Tone) => {
                let hz = i64::from(self.hz) + i64::from(detents) * i64::from(self.tone_step());
                self.set_hz(hz.clamp(i64::from(MIN_HZ), i64::from(MAX_HZ)) as u32);
            }
            Page::Tool(Tool::Notes) => {
                self.note_index = offset_index(self.note_index, detents, NOTES.len());
            }
            Page::Tool(Tool::Screen) => {
                self.timeout_index = offset_index(self.timeout_index, detents, TIMEOUTS.len());
            }
        }
    }

    fn select(&mut self) {
        match self.page {
            Page::Home => {
                let tool = Tool::ALL[self.home_index];
                if tool == Tool::Notes {
                    self.note_index = nearest_note(self.hz);
                }
                self.page = Page::Tool(tool);
            }
            Page::Tool(Tool::Tone) => self.coarse = !self.coarse,
            Page::Tool(Tool::Notes) => self.hz = NOTES[self.note_index],
            Page::Tool(Tool::Screen) => self.page = Page::Home,
        }
    }

    fn tone_step(&self) -> u32 {
        if self.coarse { 100 } else { 1 }
    }

    fn set_hz(&mut self, hz: u32) {
        self.hz = hz;
        if self.page == Page::Tool(Tool::Notes) {
            self.note_index = nearest_note(hz);
        }
    }

    /// Time until the next visible change, or None when waiting for input.
    pub fn next_change_ms(&self) -> Option<u32> {
        if self.asleep {
            return None;
        }
        let timeout = TIMEOUTS[self.timeout_index];
        let blank = (timeout > 0).then(|| timeout.saturating_sub(self.idle_ms));
        let feedback = self.feedback.map(|_| self.feedback_ms);
        blank.into_iter().chain(feedback).min()
    }

    /// Advance the inactivity and export feedback timers.
    pub fn tick(&mut self, elapsed_ms: u32) {
        let timeout = TIMEOUTS[self.timeout_index];
        if timeout != 0 {
            self.idle_ms = self.idle_ms.saturating_add(elapsed_ms);
            self.asleep = self.idle_ms >= timeout;
        }

        self.feedback_ms = self.feedback_ms.saturating_sub(elapsed_ms);
        if self.feedback_ms == 0 || self.asleep {
            self.feedback = None;
        }
    }

    /// Take the latest unconsumed Play request. The caller writes a two-second WAV
    /// at the returned frequency and reports the outcome via [Self::export_result].
    pub fn take_export(&mut self) -> Option<u32> {
        self.pending_export.take()
    }

    /// Display the export outcome briefly if the OLED is awake.
    pub fn export_result(&mut self, success: bool) {
        if !self.asleep {
            self.feedback = Some(success);
            self.feedback_ms = EXPORT_FEEDBACK_MS;
        }
    }

    /// Draw the current screen, clearing all pixels when the OLED is asleep.
    pub fn render(&self, frame: &mut Framebuffer) {
        display::render(self, frame);
    }
}

fn offset_index(index: usize, detents: i32, len: usize) -> usize {
    (index as i64 + i64::from(detents)).clamp(0, (len - 1) as i64) as usize
}

fn nearest_note(hz: u32) -> usize {
    let above = NOTES.partition_point(|&note| note < hz);
    if above == 0 {
        return 0;
    }
    if above == NOTES.len() || hz - NOTES[above - 1] <= NOTES[above] - hz {
        return above - 1;
    }
    above
}

#[cfg(test)]
mod tests;
