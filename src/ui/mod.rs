//! State and rendering for the 128 × 32 OpenDAC OLED.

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
    Music,
    Tone,
    Notes,
    Waveform,
    Noise,
    Sweep,
    Stereo,
    #[cfg(any(feature = "bench-test", test))]
    Bench,
    Screen,
    #[cfg(feature = "usb-menu")]
    Usb,
}

impl Tool {
    const ALL: [Self; 8 + cfg!(any(feature = "bench-test", test)) as usize] = [
        Self::Music,
        Self::Tone,
        Self::Notes,
        Self::Waveform,
        Self::Noise,
        Self::Sweep,
        Self::Stereo,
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
            Self::Music => {
                #[cfg(feature = "usb-menu")]
                {
                    b"LIBRARY"
                }
                #[cfg(not(feature = "usb-menu"))]
                {
                    b"MUSIC"
                }
            }
            #[cfg(any(feature = "bench-test", test))]
            Self::Bench => b"BENCH TEST",
            Self::Screen => b"SCREEN TIMEOUT",
            #[cfg(feature = "usb-menu")]
            Self::Usb => b"USB",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Home,
    Tool(Tool),
    TuneWave,
    #[cfg(feature = "usb-menu")]
    UsbStatus,
    #[cfg(feature = "usb-menu")]
    Tools,
    #[cfg(feature = "usb-menu")]
    Settings,
    #[cfg(feature = "usb-menu")]
    EditSetting,
}

#[cfg(feature = "usb-menu")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HomeItem {
    Player,
    Tools,
    Usb,
    Settings,
}

#[cfg(feature = "usb-menu")]
const SETTINGS: &[(&[u8], &[&[u8]])] = &[
    (
        b"SCREEN TIMEOUT",
        &[b"ALWAYS ON", b"15 SEC", b"30 SEC", b"60 SEC"],
    ),
    (b"AUTO ADVANCE", &[b"ON", b"OFF"]),
    (b"VOLUME LIMIT", &[b"25%", b"50%", b"75%", b"100%"]),
];

/// USB function requested by the menu.
#[cfg(feature = "usb-menu")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UsbMode {
    #[default]
    LiveControl,
    Dac,
    File,
}

#[cfg(feature = "usb-menu")]
impl UsbMode {
    const ALL: [Self; 3] = [Self::LiveControl, Self::Dac, Self::File];
}

/// Current state of a USB function, supplied by the host or firmware.
#[cfg(feature = "usb-menu")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UsbStatus {
    Active,
    Unavailable,
    DeviceOnly,
    #[default]
    Waiting,
    Connected,
    Error,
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
    #[cfg(feature = "usb-menu")]
    tools_index: usize,
    #[cfg(feature = "usb-menu")]
    setting: usize,
    #[cfg(feature = "usb-menu")]
    setting_edit: usize,
    #[cfg(feature = "usb-menu")]
    auto_advance_off: bool,
    #[cfg(feature = "usb-menu")]
    volume_limit_index: usize,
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
    #[cfg(feature = "usb-menu")]
    usb: Usb,
}

#[cfg(feature = "usb-menu")]
#[derive(Default)]
struct Usb {
    enabled: bool,
    pending: bool,
    index: usize,
    mode: UsbMode,
    status: UsbStatus,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            music: music::Music::default(),
            nano: false,
            page: Page::Home,
            home_index: 0,
            #[cfg(feature = "usb-menu")]
            tools_index: 0,
            #[cfg(feature = "usb-menu")]
            setting: 0,
            #[cfg(feature = "usb-menu")]
            setting_edit: 0,
            #[cfg(feature = "usb-menu")]
            auto_advance_off: false,
            #[cfg(feature = "usb-menu")]
            volume_limit_index: 3,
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
            #[cfg(feature = "usb-menu")]
            usb: Usb::default(),
        }
    }
}

impl Ui {
    /// Boot the Nano menu silently on Home with the player selected.
    pub fn nano() -> Self {
        Self {
            nano: true,
            ..Self::default()
        }
    }

    /// Apply a Nano control input and return the signal requested by Play.
    pub fn nano_input(&mut self, event: Event) -> Option<Signal> {
        self.pending_play = None;
        self.input(self.rocker_event(event));
        self.take_play()
    }

    /// Translate a physical rocker press on the home list into navigation.
    /// Direct preset and track commands remain available to other callers.
    pub fn rocker_event(&self, event: Event) -> Event {
        #[cfg(feature = "usb-menu")]
        if matches!(
            self.page,
            Page::Tools | Page::Settings | Page::EditSetting | Page::Tool(Tool::Usb)
        ) {
            return match event {
                Event::Previous => Event::Rotate(-1),
                Event::Next => Event::Rotate(1),
                _ => event,
            };
        }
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
        #[cfg(feature = "usb-menu")]
        if matches!(
            self.page,
            Page::Home
                | Page::Settings
                | Page::EditSetting
                | Page::Tool(Tool::Usb)
                | Page::UsbStatus
        ) {
            return false;
        }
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
                Tool::Music | Tool::Noise | Tool::Sweep | Tool::Stereo | Tool::Screen
            ),
            _ => false,
        }
    }

    pub fn asleep(&self) -> bool {
        self.asleep
    }

    fn tool(&self) -> Tool {
        #[cfg(feature = "usb-menu")]
        {
            match self.page {
                Page::Home => match self.home_item() {
                    HomeItem::Player => Tool::Music,
                    HomeItem::Tools => Tool::Tone,
                    HomeItem::Usb => Tool::Usb,
                    HomeItem::Settings => Tool::Screen,
                },
                Page::Tools => Tool::ALL[self.tools_index + 1],
                Page::Settings | Page::EditSetting => Tool::Screen,
                Page::Tool(tool) => tool,
                Page::TuneWave => Tool::Waveform,
                Page::UsbStatus => Tool::Usb,
            }
        }
        #[cfg(not(feature = "usb-menu"))]
        {
            Tool::ALL[self.home_index]
        }
    }

    fn home_len(&self) -> usize {
        #[cfg(feature = "usb-menu")]
        return 3 + usize::from(self.usb.enabled);
        #[cfg(not(feature = "usb-menu"))]
        Tool::ALL.len()
    }

    #[cfg(feature = "usb-menu")]
    fn home_item(&self) -> HomeItem {
        match self.home_index {
            0 => HomeItem::Player,
            1 => HomeItem::Tools,
            2 if self.usb.enabled => HomeItem::Usb,
            _ => HomeItem::Settings,
        }
    }

    fn tool_list(&self) -> Page {
        #[cfg(feature = "usb-menu")]
        return Page::Tools;
        #[cfg(not(feature = "usb-menu"))]
        Page::Home
    }

    #[cfg(feature = "usb-menu")]
    const TOOLS_LEN: usize = Tool::ALL.len() - 2;

    #[cfg(feature = "usb-menu")]
    fn settings_len(&self) -> usize {
        if self.music.standalone.is_some() {
            SETTINGS.len()
        } else {
            1
        }
    }

    #[cfg(feature = "usb-menu")]
    fn setting_value(&self) -> usize {
        match self.setting {
            0 => self.timeout_index,
            1 => usize::from(self.auto_advance_off),
            _ => self.volume_limit_index,
        }
    }

    fn volume_limit(&self) -> u8 {
        #[cfg(feature = "usb-menu")]
        return 25 * (self.volume_limit_index as u8 + 1);
        #[cfg(not(feature = "usb-menu"))]
        100
    }

    #[cfg(feature = "usb-menu")]
    fn settings_input(&mut self, event: Event) {
        match (self.page, event) {
            (Page::Settings, Event::Rotate(steps)) => {
                self.setting = wrap_index(self.setting, steps, self.settings_len());
            }
            (Page::Settings, Event::Select) => {
                self.setting_edit = self.setting_value();
                self.page = Page::EditSetting;
            }
            (Page::Settings, Event::Back) => self.page = Page::Home,
            (Page::EditSetting, Event::Rotate(steps)) => {
                self.setting_edit =
                    offset_index(self.setting_edit, steps, SETTINGS[self.setting].1.len());
            }
            (Page::EditSetting, Event::Select) => {
                match self.setting {
                    0 => self.timeout_index = self.setting_edit,
                    1 => self.auto_advance_off = self.setting_edit != 0,
                    _ => {
                        self.volume_limit_index = self.setting_edit;
                        let limit = self.volume_limit();
                        if let Some(browser) = &mut self.music.standalone {
                            browser.clamp_volume(limit);
                        }
                    }
                }
                self.page = Page::Settings;
            }
            (Page::EditSetting, Event::Back) => self.page = Page::Settings,
            _ => (),
        }
    }

    /// Add USB to Home while preserving the current selection.
    #[cfg(feature = "usb-menu")]
    pub fn enable_usb(&mut self) {
        if !self.usb.enabled {
            self.home_index += usize::from(self.home_item() == HomeItem::Settings);
            self.usb.enabled = true;
        }
    }

    /// USB function requested by local input. Live Control is the boot default.
    #[cfg(feature = "usb-menu")]
    pub fn usb_mode(&self) -> UsbMode {
        self.usb.mode
    }

    /// Take a confirmed menu selection, including a selection of the current mode.
    #[cfg(feature = "usb-menu")]
    pub fn take_usb_request(&mut self) -> Option<UsbMode> {
        core::mem::take(&mut self.usb.pending).then_some(self.usb.mode)
    }

    /// Synchronize a change made by firmware, returning from the affected status page.
    #[cfg(feature = "usb-menu")]
    pub fn set_usb_mode(&mut self, mode: UsbMode) {
        if self.usb.mode != mode {
            self.usb.mode = mode;
            self.usb.pending = false;
            self.usb.status = UsbStatus::Waiting;
            if self.page == Page::UsbStatus {
                self.page = Page::Tool(Tool::Usb);
            }
        }
    }

    /// Display the current state of the requested USB function.
    #[cfg(feature = "usb-menu")]
    pub fn set_usb_status(&mut self, mode: UsbMode, status: UsbStatus) {
        if self.usb.mode == mode {
            self.usb.status = status;
        }
    }

    #[cfg(feature = "usb-menu")]
    fn usb_input(&mut self, event: Event) {
        match (self.page, event) {
            (Page::Tool(Tool::Usb), Event::Rotate(detents)) => {
                self.usb.index = offset_index(self.usb.index, detents, UsbMode::ALL.len());
            }
            (Page::Tool(Tool::Usb), Event::Select) => {
                self.set_usb_mode(UsbMode::ALL[self.usb.index]);
                self.usb.pending = true;
                self.page = Page::UsbStatus;
            }
            (Page::Tool(Tool::Usb), Event::Back) => self.page = Page::Home,
            (Page::UsbStatus, Event::Back | Event::Play) => {
                self.set_usb_mode(UsbMode::LiveControl);
                self.usb.pending = false;
                self.page = Page::Tool(Tool::Usb);
            }
            _ => (),
        }
        self.feedback = None;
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
        let index = *self.choices.get(self.tool() as usize)?;
        self.options().get(index).copied()
    }

    fn signal(&self) -> Signal {
        #[cfg(any(feature = "bench-test", test))]
        if self.tool() == Tool::Bench {
            return Signal::BenchTest;
        }
        if self.nano && self.tool() == Tool::Notes {
            let index = if self.page == self.tool_list() {
                nearest_note(self.hz)
            } else {
                self.note_index
            };
            return Signal::Sine(NOTES[index]);
        }
        self.choice()
            .map_or(Signal::Sine(self.hz), |(_, make)| make(self.hz))
    }

    fn change_choice(&mut self, steps: i32) {
        let len = self.options().len();
        let index = self.tool() as usize;
        let index = &mut self.choices[index];
        *index = offset_index(*index, steps, len);
    }

    fn preset(&mut self, forward: bool) {
        if self.tool() == Tool::Screen {
            return;
        }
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
        if let Some(browser) = &mut self.music.standalone {
            browser.scroll_ms = 0;
        }
        if self.asleep {
            self.asleep = false;
            return;
        }

        #[cfg(feature = "usb-menu")]
        match self.page {
            Page::Home => {
                match event {
                    Event::Rotate(steps) => {
                        self.home_index = wrap_index(self.home_index, steps, self.home_len());
                    }
                    Event::Select | Event::Play if self.home_item() == HomeItem::Player => {
                        self.music_input(event);
                    }
                    Event::Select => {
                        self.page = match self.home_item() {
                            HomeItem::Player => unreachable!(),
                            HomeItem::Tools => Page::Tools,
                            HomeItem::Usb => Page::Tool(Tool::Usb),
                            HomeItem::Settings => Page::Settings,
                        };
                        self.feedback = None;
                    }
                    _ => (),
                }
                return;
            }
            Page::Settings | Page::EditSetting => return self.settings_input(event),
            _ => (),
        }

        #[cfg(feature = "usb-menu")]
        if matches!(self.page, Page::Tool(Tool::Usb) | Page::UsbStatus) {
            return self.usb_input(event);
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
                self.page = match self.page {
                    Page::TuneWave => Page::Tool(Tool::Waveform),
                    #[cfg(feature = "usb-menu")]
                    Page::Tools => Page::Home,
                    _ => self.tool_list(),
                };
            }
            Event::Play if self.tool() != Tool::Screen => {
                let signal = self.signal();
                #[cfg(any(feature = "bench-test", test))]
                if signal == Signal::BenchTest {
                    self.page = Page::Tool(Tool::Bench);
                }
                self.pending_play = Some(signal);
                self.feedback = None;
            }
            Event::Export if !self.nano && self.tool() != Tool::Screen => {
                self.pending_export = Some(self.signal());
                self.feedback = None;
            }
            Event::Play | Event::Export => (),
            Event::Previous => self.preset(false),
            Event::Next => self.preset(true),
        }
    }

    fn rotate(&mut self, detents: i32) {
        match self.page {
            Page::Home => {
                self.home_index = wrap_index(self.home_index, detents, self.home_len());
            }
            #[cfg(feature = "usb-menu")]
            Page::Tools => {
                self.tools_index = wrap_index(self.tools_index, detents, Self::TOOLS_LEN)
            }
            #[cfg(feature = "usb-menu")]
            Page::Settings | Page::EditSetting => unreachable!(),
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
            #[cfg(feature = "usb-menu")]
            Page::Tool(Tool::Usb) | Page::UsbStatus => unreachable!(),
            Page::Tool(Tool::Screen) => {
                self.timeout_index = offset_index(self.timeout_index, detents, TIMEOUTS.len());
            }
        }
    }

    fn select(&mut self) {
        match self.page {
            page if page == self.tool_list() => {
                let tool = self.tool();
                if tool == Tool::Notes {
                    self.note_index = nearest_note(self.hz);
                }
                self.page = Page::Tool(tool);
            }
            Page::Tool(Tool::Tone) | Page::TuneWave => self.coarse = !self.coarse,
            Page::Tool(Tool::Notes) => self.hz = NOTES[self.note_index],
            Page::Tool(Tool::Waveform) => self.page = Page::TuneWave,
            Page::Tool(Tool::Music) => unreachable!(),
            #[cfg(feature = "usb-menu")]
            Page::Tool(Tool::Usb) | Page::UsbStatus => unreachable!(),
            #[cfg(any(feature = "bench-test", test))]
            Page::Tool(Tool::Bench) => self.page = self.tool_list(),
            Page::Tool(Tool::Screen | Tool::Noise | Tool::Sweep | Tool::Stereo) => {
                self.page = self.tool_list();
            }
            _ => unreachable!(),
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

        let scroll = self.music_list_visible();
        if let Some(browser) = &mut self.music.standalone {
            browser.volume_ms = browser.volume_ms.saturating_sub(elapsed_ms);
            if scroll {
                browser.scroll_ms = browser.scroll_ms.wrapping_add(elapsed_ms);
            }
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
        if self.music_open() && !self.asleep && (!self.nano || self.music.standalone.is_some()) {
            display::music(frame, self, name);
        } else {
            self.render(frame);
        }
    }
}

fn wrap_index(index: usize, steps: i32, len: usize) -> usize {
    // Only finite tool and settings menus wrap.
    let next = index + steps.rem_euclid(len as i32) as usize;
    if next >= len { next - len } else { next }
}

pub(crate) fn offset_index(index: usize, detents: i32, len: usize) -> usize {
    index.saturating_add_signed(detents as isize).min(len - 1)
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
