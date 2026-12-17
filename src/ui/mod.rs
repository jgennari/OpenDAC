//! State and rendering for the 128 × 32 EchoLab OLED.

mod display;
mod music;
pub use music::{Directory, LibraryCommand, LibraryView, MusicCommand, Transport};

#[cfg(any(feature = "bench-test", test))]
use crate::signal::BENCH_DURATION_MS;
use crate::signal::Signal;

pub use display::Framebuffer;

const MIN_HZ: u32 = 20;
const MAX_HZ: u32 = 20_000;
const PRESETS: [u32; 10] = [20, 50, 100, 250, 440, 1_000, 2_000, 5_000, 10_000, 20_000];
const TIMEOUTS: [u32; 4] = [0, 15_000, 30_000, 60_000];
const EXPORT_FEEDBACK_MS: u32 = 1_800;
const NANO_BENCH_HZ: u32 = 1_000;
// Append the Nano-only entry internally to preserve the shared tool indices.
const NANO_BENCH_INDEX: usize = Tool::ALL.len();

// Equal temperament, A4 = 440 Hz. MIDI notes 21–108 (A0–C8), rounded to whole Hz.
pub(crate) const NOTES: [u32; 88] = [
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
    /// Headless WAV export and legacy wire input.
    Export,
    Previous,
    Next,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Tone,
    Notes,
    Waveform,
    Noise,
    Sweep,
    Stereo,
    Music,
    #[cfg(any(feature = "bench-test", test))]
    Bench,
    Screen,
    SignalBench,
}

impl Tool {
    const ALL: [Self; 8 + cfg!(any(feature = "bench-test", test)) as usize] = [
        Self::Tone,
        Self::Notes,
        Self::Waveform,
        Self::Noise,
        Self::Sweep,
        Self::Stereo,
        Self::Music,
        #[cfg(any(feature = "bench-test", test))]
        Self::Bench,
        Self::Screen,
    ];

    fn title(self) -> &'static [u8] {
        match self {
            Self::Tone => b"SINE TONE",
            Self::Notes => b"NOTE TO HZ",
            Self::Waveform => b"WAVEFORM",
            Self::Noise => b"NOISE",
            Self::Sweep => b"SWEEP",
            Self::Stereo => b"STEREO CHECK",
            Self::Music => b"MUSIC",
            #[cfg(any(feature = "bench-test", test))]
            Self::Bench => b"BENCH TEST",
            Self::Screen => b"SCREEN TIMEOUT",
            Self::SignalBench => b"SIGNAL BENCH",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Home,
    Tool(Tool),
    TuneWave,
}

// Keep each label next to the signal that Play captures.
type Choice = (&'static [u8], fn(u32) -> Signal);
const WAVES: &[Choice] = &[
    (b"SQUARE", Signal::Square),
    (b"TRIANGLE", Signal::Triangle),
    (b"SAW", Signal::Saw),
    (b"SINE", Signal::Sine),
];
const NOISE: &[Choice] = &[
    (b"WHITE", |_| Signal::White),
    (b"PINK", |_| Signal::Pink),
    (b"BROWN", |_| Signal::Brown),
];
const SWEEPS: &[Choice] = &[(b"LINEAR", |_| Signal::Linear), (b"LOG", |_| Signal::Log)];
const STEREO: &[Choice] = &[
    (b"LEFT", |_| Signal::Left),
    (b"RIGHT", |_| Signal::Right),
    (b"IN PHASE", |_| Signal::InPhase),
    (b"INVERT R", |_| Signal::AntiPhase),
];

/// The current screen, selected signal and pending playback and WAV requests.
pub struct Ui {
    music: music::Music,
    nano: bool,
    page: Page,
    home_index: usize,
    hz: u32,
    coarse: bool,
    note_index: usize,
    timeout_index: usize,
    idle_ms: u32,
    asleep: bool,
    choices: [usize; Tool::ALL.len()],
    pending_play: Option<Signal>,
    #[cfg(any(feature = "bench-test", test))]
    bench_elapsed: Option<u32>,
    pending_export: Option<Signal>,
    feedback: Option<bool>,
    feedback_ms: u32,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            music: music::Music::default(),
            nano: false,
            page: Page::Home,
            home_index: 0,
            hz: 440,
            coarse: false,
            note_index: nearest_note(440),
            timeout_index: 0,
            idle_ms: 0,
            asleep: false,
            choices: [0; Tool::ALL.len()],
            pending_play: None,
            #[cfg(any(feature = "bench-test", test))]
            bench_elapsed: None,
            pending_export: None,
            feedback: None,
            feedback_ms: 0,
        }
    }
}

impl Ui {
    /// Boot the Nano menu silently on Home with Signal Bench selected.
    pub fn nano() -> Self {
        Self {
            nano: true,
            home_index: NANO_BENCH_INDEX,
            hz: NANO_BENCH_HZ,
            note_index: nearest_note(NANO_BENCH_HZ),
            ..Self::default()
        }
    }

    /// Apply a Nano control input and take the signal for opening the idle bench editor.
    pub fn nano_input(&mut self, event: Event) -> Option<Signal> {
        self.pending_play = None;
        self.input(self.rocker_event(event));
        self.take_play()
    }

    /// Translate a physical rocker press on the home list into navigation.
    /// Direct preset and track commands remain available to other callers.
    pub fn rocker_event(&self, event: Event) -> Event {
        match (self.page, event) {
            (Page::Home, Event::Previous) => Event::Rotate(-1),
            (Page::Home, Event::Next) => Event::Rotate(1),
            _ => event,
        }
    }

    /// The selected sine tone frequency, in whole Hz.
    pub fn hz(&self) -> u32 {
        self.hz
    }

    /// Inputs that keep the current oscillator selected while adjusting pitch or step.
    pub fn tunes_in_place(&self, event: Event) -> bool {
        match event {
            Event::Rotate(_) => matches!(self.page, Page::Tool(Tool::Tone) | Page::TuneWave),
            Event::Select => matches!(
                self.page,
                Page::Tool(Tool::Tone | Tool::Notes) | Page::TuneWave
            ),
            #[cfg(any(feature = "bench-test", test))]
            Event::Previous | Event::Next if self.tool() == Tool::Bench => false,
            Event::Previous | Event::Next => !matches!(
                self.tool(),
                Tool::Music | Tool::Noise | Tool::Sweep | Tool::Stereo
            ),
            _ => false,
        }
    }

    pub fn asleep(&self) -> bool {
        self.asleep
    }

    fn tool(&self) -> Tool {
        Tool::ALL
            .get(self.home_index)
            .copied()
            .unwrap_or(Tool::SignalBench)
    }

    fn home_len(&self) -> usize {
        Tool::ALL.len() + usize::from(self.nano)
    }

    fn options(&self) -> &'static [Choice] {
        match self.tool() {
            Tool::Waveform => WAVES,
            Tool::Noise => NOISE,
            Tool::Sweep => SWEEPS,
            Tool::Stereo => STEREO,
            _ => &[],
        }
    }

    fn choice(&self) -> Option<Choice> {
        let index = *self.choices.get(self.home_index)?;
        self.options().get(index).copied()
    }

    fn signal(&self) -> Signal {
        #[cfg(any(feature = "bench-test", test))]
        if self.tool() == Tool::Bench {
            return Signal::BenchTest;
        }
        self.choice()
            .map_or(Signal::Sine(self.hz), |(_, make)| make(self.hz))
    }

    fn change_choice(&mut self, steps: i32) {
        let len = self.options().len();
        let index = &mut self.choices[self.home_index];
        *index = offset_index(*index, steps, len);
    }

    fn preset(&mut self, forward: bool) {
        #[cfg(any(feature = "bench-test", test))]
        if self.tool() == Tool::Bench {
            return;
        }
        if matches!(self.tool(), Tool::Noise | Tool::Sweep | Tool::Stereo) {
            self.change_choice(if forward { 1 } else { -1 });
            return;
        }
        let next = if forward {
            PRESETS.iter().find(|&&hz| hz > self.hz)
        } else {
            PRESETS.iter().rev().find(|&&hz| hz < self.hz)
        };
        if let Some(&hz) = next {
            self.set_hz(hz);
        }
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

        if self.music_selected() && !(self.page == Page::Home && matches!(event, Event::Rotate(_)))
        {
            return self.music_input(event);
        }

        #[cfg(any(feature = "bench-test", test))]
        if self.page == Page::Tool(Tool::Bench) && event != Event::Export {
            self.clear_bench_elapsed();
        }

        match event {
            Event::Rotate(detents) => self.rotate(detents),
            Event::Select => self.select(),
            Event::Back => {
                self.page = if self.page == Page::TuneWave {
                    Page::Tool(Tool::Waveform)
                } else {
                    Page::Home
                }
            }
            Event::Play => {
                let signal = match (self.nano, self.tool()) {
                    (true, Tool::Screen | Tool::SignalBench) => return,
                    (true, Tool::Notes) => {
                        let index = if self.page == Page::Home {
                            nearest_note(self.hz)
                        } else {
                            self.note_index
                        };
                        Signal::Sine(NOTES[index])
                    }
                    _ => self.signal(),
                };
                #[cfg(any(feature = "bench-test", test))]
                if signal == Signal::BenchTest {
                    self.page = Page::Tool(Tool::Bench);
                }
                self.pending_play = Some(signal);
                self.feedback = None;
            }
            Event::Export if !self.nano => {
                self.pending_export = Some(self.signal());
                self.feedback = None;
            }
            Event::Export => (),
            Event::Previous => self.preset(false),
            Event::Next => self.preset(true),
        }
    }

    fn rotate(&mut self, detents: i32) {
        match self.page {
            Page::Home => {
                self.home_index = (self.home_index as i64 + i64::from(detents))
                    .rem_euclid(self.home_len() as i64) as usize;
            }
            Page::Tool(Tool::Tone) | Page::TuneWave => {
                let hz = i64::from(self.hz) + i64::from(detents) * i64::from(self.tone_step());
                self.set_hz(hz.clamp(i64::from(MIN_HZ), i64::from(MAX_HZ)) as u32);
            }
            Page::Tool(Tool::Noise | Tool::Sweep | Tool::Stereo | Tool::Waveform) => {
                self.change_choice(detents)
            }
            Page::Tool(Tool::Notes) => {
                self.note_index = offset_index(self.note_index, detents, NOTES.len());
            }
            #[cfg(any(feature = "bench-test", test))]
            Page::Tool(Tool::Bench) => (),
            Page::Tool(Tool::Music) => unreachable!(),
            Page::Tool(Tool::SignalBench) => unreachable!(),
            Page::Tool(Tool::Screen) => {
                self.timeout_index = offset_index(self.timeout_index, detents, TIMEOUTS.len());
            }
        }
    }

    fn select(&mut self) {
        match self.page {
            Page::Home => {
                let tool = self.tool();
                if tool == Tool::SignalBench {
                    self.pending_play = Some(Signal::Sine(NANO_BENCH_HZ));
                    return;
                }
                if tool == Tool::Notes {
                    self.note_index = nearest_note(self.hz);
                }
                self.page = Page::Tool(tool);
            }
            Page::Tool(Tool::Tone) | Page::TuneWave => self.coarse = !self.coarse,
            Page::Tool(Tool::Notes) => self.hz = NOTES[self.note_index],
            Page::Tool(Tool::Waveform) => self.page = Page::TuneWave,
            Page::Tool(Tool::Music) => unreachable!(),
            Page::Tool(Tool::SignalBench) => unreachable!(),
            #[cfg(any(feature = "bench-test", test))]
            Page::Tool(Tool::Bench) => self.page = Page::Home,
            Page::Tool(Tool::Screen | Tool::Noise | Tool::Sweep | Tool::Stereo) => {
                self.page = Page::Home
            }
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

    #[cfg(any(feature = "bench-test", test))]
    /// Update the focused Bench Test page from the host's playback clock.
    /// Report zero when output starts and 30,000 ms when it finishes naturally.
    pub fn set_bench_elapsed(&mut self, elapsed_ms: u32) {
        if self.page == Page::Tool(Tool::Bench) {
            if self.bench_running() || self.bench_elapsed.is_none() {
                self.idle_ms = 0;
                self.asleep = false;
            }
            self.bench_elapsed = Some(elapsed_ms.min(BENCH_DURATION_MS));
        }
    }

    #[cfg(any(feature = "bench-test", test))]
    /// Return the Bench Test page to ready after cancellation or output failure.
    pub fn clear_bench_elapsed(&mut self) {
        self.bench_elapsed = None;
    }

    fn bench_running(&self) -> bool {
        #[cfg(any(feature = "bench-test", test))]
        {
            self.bench_elapsed.is_some_and(|ms| ms < BENCH_DURATION_MS)
        }
        #[cfg(not(any(feature = "bench-test", test)))]
        false
    }

    /// Time until the next visible change, or None when waiting for input.
    pub fn next_change_ms(&self) -> Option<u32> {
        if self.asleep {
            return None;
        }
        let timeout = TIMEOUTS[self.timeout_index];
        let blank =
            (timeout > 0 && !self.bench_running()).then(|| timeout.saturating_sub(self.idle_ms));
        let feedback = self.feedback.map(|_| self.feedback_ms);
        let volume = self.music.standalone.as_ref().and_then(|browser| {
            (self.music_now_playing() && browser.volume_ms != 0).then_some(browser.volume_ms)
        });
        blank.into_iter().chain(feedback).chain(volume).min()
    }

    /// Advance the inactivity and export feedback timers.
    pub fn tick(&mut self, elapsed_ms: u32) {
        let timeout = TIMEOUTS[self.timeout_index];
        if timeout != 0 && !self.bench_running() {
            self.idle_ms = self.idle_ms.saturating_add(elapsed_ms);
            self.asleep = self.idle_ms >= timeout;
        }

        if let Some(browser) = &mut self.music.standalone {
            browser.volume_ms = browser.volume_ms.saturating_sub(elapsed_ms);
        }
        self.feedback_ms = self.feedback_ms.saturating_sub(elapsed_ms);
        if self.feedback_ms == 0 || self.asleep {
            self.feedback = None;
        }
    }

    /// Take the latest playback request. The host controls output and stopping.
    pub fn take_play(&mut self) -> Option<Signal> {
        self.pending_play.take()
    }

    /// Take the latest unconsumed Export request. Report the outcome via [Self::export_result].
    pub fn take_export(&mut self) -> Option<Signal> {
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

    /// Supply the current library entry name, including its extension.
    pub fn render_with_title(&self, frame: &mut Framebuffer, name: &str) {
        if !self.nano && self.page == Page::Tool(Tool::Music) && !self.asleep {
            display::music(frame, self, name);
        } else {
            self.render(frame);
        }
    }
}

pub(crate) fn offset_index(index: usize, detents: i32, len: usize) -> usize {
    (index as i64 + i64::from(detents)).clamp(0, (len - 1) as i64) as usize
}

pub(crate) fn nearest_note(hz: u32) -> usize {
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
