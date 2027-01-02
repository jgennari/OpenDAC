//! State and rendering for the 128 × 32 OpenDAC OLED.

pub mod display;
pub mod hold;
mod music;
pub mod peq;
pub use music::{Directory, LibraryCommand, LibraryView, MusicCommand, MusicFormat, Transport};

use crate::battery::{Battery, Supply};
use crate::signal::BENCH_DURATION_MS;
use crate::signal::Signal;

pub use display::{
    EqSnapshot, Framebuffer, MusicList, MusicRow, ReadFeedback, SettingsSnapshot, music_characters,
    readable_music_label, same_music_label,
};

const MIN_HZ: u32 = 20;
const MAX_HZ: u32 = 20_000;
const PRESETS: [u32; 10] = [20, 50, 100, 250, 440, 1_000, 2_000, 5_000, 10_000, 20_000];
const TIMEOUTS: [u32; 4] = [0, 15_000, 30_000, 60_000];
const AUTO_POWER_OFF_MS: [u32; 6] = [0, 60_000, 180_000, 300_000, 600_000, 900_000];
const EXPORT_FEEDBACK_MS: u32 = 1_800;
const VOLUME_FEEDBACK_MS: u32 = 1_200;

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
    /// Debounced wheel press and release, independent of the classified action.
    WheelPress,
    WheelRelease,
    /// One of ten visible hold steps.
    WheelPreview(u8),
    WheelClick,
    WheelHold,
    Back,
    Play,
    /// Local Play-button hold.
    Stop,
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
    Bench,
    Screen,
    Usb,
}

impl Tool {
    const ALL: [Self; 9] = [
        Self::Music,
        Self::Tone,
        Self::Notes,
        Self::Waveform,
        Self::Noise,
        Self::Sweep,
        Self::Stereo,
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
            Self::Music => b"LIBRARY",
            Self::Bench => b"BENCH TEST",
            Self::Screen => b"SCREEN TIMEOUT",
            Self::Usb => b"USB",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Home,
    Equalizer,
    Tool(Tool),
    TuneWave,
    UsbStatus,
    Tools,
    Settings,
    DisplaySettings,
    EditWheelPosition,
    EditSetting,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LiveTool {
    Idle,
    Playing,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HomeItem {
    Player,
    Tools,
    Usb,
    Settings,
}

const SETTINGS: &[(&[u8], &[&[u8]])] = &[
    (b"TIMEOUT", &[b"ALWAYS ON", b"15 SEC", b"30 SEC", b"60 SEC"]),
    (
        b"AUTO POWER OFF",
        &[b"OFF", b"1 MIN", b"3 MIN", b"5 MIN", b"10 MIN", b"15 MIN"],
    ),
    (b"AUTO ADVANCE", &[b"ON", b"OFF"]),
    (b"VOL LIMIT", &[b"25%", b"50%", b"75%", b"100%"]),
    (b"STARTUP VOLUME", &[b"SAFE", b"LAST USED", b"FIXED"]),
    (b"FIXED VOLUME", &[]),
    (b"DISPLAY", &[]),
];

const STARTUP_VOLUME: usize = 4;
const FIXED_VOLUME: usize = 5;
const DISPLAY_SETTING: usize = 6;
const EQUALIZER_SETTING: usize = SETTINGS.len();
const SAFE_VOLUME: u8 = 15;

#[derive(Clone, Copy)]
#[repr(u8)]
enum StartupVolume {
    Safe,
    LastUsed,
    Fixed,
}

/// USB function requested by the menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UsbMode {
    #[default]
    Control,
    Dac,
    File,
}

impl UsbMode {
    const ALL: [Self; 3] = [Self::Control, Self::Dac, Self::File];
}

/// Current state of a USB function, supplied by the host or firmware.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UsbStatus {
    Active,
    Unavailable,
    DeviceOnly,
    #[default]
    Waiting,
    Connected,
    Sharing,
    Error,
}

/// Only report causes that the USB transport can identify.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsbDacCause {
    RateUnsupported,
    ConnectionLost,
}

/// Diagnostics and recovery capability are independent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UsbDacError {
    pub cause: Option<UsbDacCause>,
    pub code: Option<u8>,
    pub retry: bool,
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
    peq: peq::Equalizer,
    peq_return: Page,
    nano: bool,
    page: Page,
    home_index: usize,
    tools_index: usize,
    setting: usize,
    setting_edit: usize,
    rebuild_pending: bool,
    rebuild_accepted: bool,
    auto_advance_off: bool,
    volume_limit_index: usize,
    volume: u8,
    startup_volume: StartupVolume,
    fixed_volume: u8,
    wheel_right: bool,
    settings_restored: bool,
    volume_ms: u32,
    volume_wheel_ms: u32,
    volume_wheel_step: i8,
    hz: u32,
    coarse: bool,
    note_index: usize,
    timeout_index: usize,
    auto_power_off_index: usize,
    idle_ms: u32,
    nav_scroll_ms: u32,
    asleep: bool,
    wheel_preview: u8,
    wheel_pressed: bool,
    choices: [usize; Tool::ALL.len()],
    pending_play: Option<Signal>,
    live_tool: LiveTool,
    bench_elapsed: Option<u32>,
    pending_export: Option<Signal>,
    feedback: Option<bool>,
    feedback_ms: u32,
    usb: Usb,
    battery: Option<Battery>,
}

#[derive(Default)]
struct Usb {
    enabled: bool,
    pending: bool,
    index: usize,
    mode: UsbMode,
    status: UsbStatus,
    dac_error: Option<UsbDacError>,
    meters: Option<[UsbMeter; 2]>,
}

#[derive(Clone, Copy, Default)]
struct UsbMeter {
    level: u8,
    hold: u8,
    hold_samples: u8,
}

impl UsbMeter {
    fn pixels(self) -> (u8, u8) {
        (
            self.level.div_ceil(2).min(29),
            self.hold.div_ceil(2).min(29),
        )
    }
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            music: music::Music::default(),
            peq: peq::Equalizer::default(),
            peq_return: Page::Settings,
            nano: false,
            page: Page::Home,
            home_index: 0,
            tools_index: 0,
            setting: 0,
            setting_edit: 0,
            rebuild_pending: false,
            rebuild_accepted: false,
            auto_advance_off: false,
            volume_limit_index: 3,
            volume: 100,
            startup_volume: StartupVolume::Safe,
            fixed_volume: SAFE_VOLUME,
            wheel_right: true,
            settings_restored: false,
            volume_ms: 0,
            volume_wheel_ms: 0,
            volume_wheel_step: 0,
            hz: 440,
            coarse: false,
            note_index: nearest_note(440),
            timeout_index: 0,
            auto_power_off_index: 3,
            idle_ms: 0,
            nav_scroll_ms: 0,
            asleep: false,
            wheel_preview: 0,
            wheel_pressed: false,
            choices: [0; Tool::ALL.len()],
            pending_play: None,
            live_tool: LiveTool::Idle,
            bench_elapsed: None,
            pending_export: None,
            feedback: None,
            feedback_ms: 0,
            usb: Usb::default(),
            battery: None,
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

    /// Board-facing equalizer requests and reports.
    pub fn equalizer(&mut self) -> &mut peq::Equalizer {
        &mut self.peq
    }

    pub fn equalizer_open(&self) -> bool {
        self.page == Page::Equalizer
    }

    /// Whether the foreground can show a PEQ response.
    pub fn equalizer_visible(&self) -> bool {
        self.page == Page::Equalizer && !self.asleep
    }

    /// Open PEQ over a local caller. Signal tools and USB keep their own controls.
    pub fn open_equalizer(&mut self) -> bool {
        if !self.peq.available || !matches!(self.page, Page::Settings | Page::Tool(Tool::Music)) {
            return false;
        }
        if self.page == Page::Settings {
            self.setting = EQUALIZER_SETTING;
            self.rebuild_accepted = false;
        }
        self.enter_equalizer();
        true
    }

    fn enter_equalizer(&mut self) {
        self.peq_return = self.page;
        self.page = Page::Equalizer;
        self.peq.enter();
    }

    /// Apply a Nano control input and return the signal requested by Play.
    pub fn nano_input(&mut self, event: Event) -> Option<Signal> {
        self.pending_play = None;
        self.input(self.rocker_event(event));
        self.take_play()
    }

    /// Focus the editor immediately after [Self::nano_input] requests a signal.
    pub fn begin_live_tool(&mut self) {
        if self.page == Page::Tools {
            self.select();
        }
        self.live_tool = LiveTool::Playing;
        self.volume_ms = 0;
        self.set_bench_elapsed(0);
    }

    /// Edit the desired signal in place. Back requests output teardown.
    pub fn live_tool_input(&mut self, event: Event) -> Option<Signal> {
        if self.live_tool == LiveTool::Idle {
            return None;
        }
        let Some(event) = self.wheel_input(event) else {
            return Some(self.signal());
        };
        if !(self.wake_for_input(event)
            || event == Event::Stop
            || event == Event::Play && self.live_tool == LiveTool::Playing)
        {
            return Some(self.signal());
        }

        match event {
            Event::Back | Event::Stop => {
                self.end_live_tool();
                return None;
            }
            Event::Play => {
                self.live_tool = if self.live_tool_paused() {
                    LiveTool::Playing
                } else {
                    LiveTool::Paused
                };
            }
            Event::Rotate(detents) => self.rotate(detents),
            Event::Select => match self.page {
                Page::Tool(Tool::Waveform) => {
                    self.page = Page::TuneWave;
                    self.coarse = false;
                }
                Page::TuneWave if self.coarse => self.page = Page::Tool(Tool::Waveform),
                Page::Tool(Tool::Tone | Tool::Notes) | Page::TuneWave => self.select(),
                _ => (),
            },
            Event::Previous => self.adjust_volume(-1),
            Event::Next => self.adjust_volume(1),
            _ => (),
        }
        Some(self.signal())
    }

    pub fn live_tool_paused(&self) -> bool {
        self.live_tool == LiveTool::Paused
    }

    /// Leave the edited settings in place and retain a completed bench result.
    pub fn end_live_tool(&mut self) {
        if self.live_tool != LiveTool::Idle {
            self.live_tool = LiveTool::Idle;
            self.volume_ms = 0;
            if self.bench_elapsed != Some(BENCH_DURATION_MS) {
                self.clear_bench_elapsed();
            }
        }
    }

    /// Translate a physical rocker press on the home list into navigation.
    /// Direct preset and track commands remain available to other callers.
    pub fn rocker_event(&self, event: Event) -> Event {
        if matches!(
            self.page,
            Page::Tools
                | Page::Settings
                | Page::DisplaySettings
                | Page::EditWheelPosition
                | Page::EditSetting
                | Page::Tool(Tool::Usb)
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
        if matches!(
            self.page,
            Page::Home
                | Page::Equalizer
                | Page::Settings
                | Page::DisplaySettings
                | Page::EditWheelPosition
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
        match self.page {
            Page::Home => match self.home_item() {
                HomeItem::Player => Tool::Music,
                HomeItem::Tools => Tool::Tone,
                HomeItem::Usb => Tool::Usb,
                HomeItem::Settings => Tool::Screen,
            },
            Page::Tools => Tool::ALL[self.tools_index + 1],
            Page::Equalizer
            | Page::Settings
            | Page::DisplaySettings
            | Page::EditWheelPosition
            | Page::EditSetting => Tool::Screen,
            Page::Tool(tool) => tool,
            Page::TuneWave => Tool::Waveform,
            Page::UsbStatus => Tool::Usb,
        }
    }

    fn home_len(&self) -> usize {
        3 + usize::from(self.usb.enabled)
    }

    fn home_item(&self) -> HomeItem {
        match self.home_index {
            0 => HomeItem::Player,
            1 => HomeItem::Tools,
            2 if self.usb.enabled => HomeItem::Usb,
            _ => HomeItem::Settings,
        }
    }

    fn tool_list(&self) -> Page {
        Page::Tools
    }

    const TOOLS_LEN: usize = Tool::ALL.len() - 2;

    fn settings_len(&self) -> usize {
        if self.music.standalone.is_some() {
            self.rebuild_library_setting() + 1
        } else if self.peq.available {
            EQUALIZER_SETTING + 1
        } else {
            3
        }
    }

    fn display_setting(&self) -> usize {
        if self.music.standalone.is_some() || self.peq.available {
            DISPLAY_SETTING
        } else {
            2
        }
    }

    fn rebuild_library_setting(&self) -> usize {
        SETTINGS.len() + usize::from(self.peq.available)
    }

    /// Publish battery observations without waking the display or changing navigation.
    /// Returns whether the current presentation needs a redraw.
    pub fn set_battery(&mut self, mut battery: Battery) -> bool {
        battery.level = battery.level.filter(|level| *level <= 4);
        battery.percent = battery.percent.filter(|percent| *percent <= 100);
        if battery.supply == Supply::Usb {
            battery.level = None;
        }
        if battery.level.is_none() {
            battery.percent = None;
        }
        battery.low &= battery.supply == Supply::Battery && battery.level.is_some();

        let previous = self.battery.replace(battery);
        if self.asleep || previous == Some(battery) {
            return false;
        }
        if display::battery_badge_changed(previous, battery) {
            return true;
        }
        let warning = |state: Battery| state.low.then_some(state.percent);
        self.music_now_playing()
            && self.music.standalone.is_some()
            && self.transport() != Some(Transport::Failed)
            && previous.and_then(warning) != warning(battery)
    }

    fn setting_value(&self) -> usize {
        match self.setting {
            0 => self.timeout_index,
            1 => self.auto_power_off_index,
            2 => usize::from(self.auto_advance_off),
            STARTUP_VOLUME => self.startup_volume as usize,
            FIXED_VOLUME => self.fixed_volume as usize,
            _ => self.volume_limit_index,
        }
    }

    /// The committed auto power-off delay, in milliseconds. Zero disables it.
    pub fn auto_power_off_ms(&self) -> u32 {
        AUTO_POWER_OFF_MS[self.auto_power_off_index]
    }

    /// Whether the committed wheel position is on the right.
    pub fn wheel_right(&self) -> bool {
        self.wheel_right
    }

    fn volume_limit(&self) -> u8 {
        25 * (self.volume_limit_index as u8 + 1)
    }

    /// Encode the committed preferences and current volume for persistent storage.
    /// Keep the original payload for Left. Format 2 uses the same fields with Right.
    pub fn settings_bytes(&self) -> [u8; 8] {
        [
            if self.wheel_right { 2 } else { 1 },
            self.volume,
            self.volume_limit_index as u8,
            self.timeout_index as u8,
            self.auto_power_off_index as u8,
            u8::from(self.auto_advance_off),
            self.startup_volume as u8,
            self.fixed_volume,
        ]
    }

    /// Restore valid preferences and apply the startup volume. Call during setup.
    /// An invalid payload leaves the UI unchanged.
    pub fn restore_settings(&mut self, bytes: [u8; 8]) -> bool {
        let [
            version,
            last,
            limit,
            timeout,
            power_off,
            advance_off,
            mode,
            fixed,
        ] = bytes;
        let Some(startup_volume) = Self::startup_volume_mode(mode as usize) else {
            return false;
        };
        if !matches!(version, 1 | 2)
            || last > 100
            || limit >= 4
            || timeout as usize >= TIMEOUTS.len()
            || power_off as usize >= AUTO_POWER_OFF_MS.len()
            || advance_off > 1
            || fixed > 100
        {
            return false;
        }

        self.volume_limit_index = limit as usize;
        self.timeout_index = timeout as usize;
        self.auto_power_off_index = power_off as usize;
        self.auto_advance_off = advance_off != 0;
        self.startup_volume = startup_volume;
        self.fixed_volume = fixed;
        self.wheel_right = version == 2;
        self.volume = match startup_volume {
            StartupVolume::Safe => last.min(SAFE_VOLUME),
            StartupVolume::LastUsed => last,
            StartupVolume::Fixed => fixed,
        }
        .min(self.volume_limit());
        self.volume_wheel_ms = 0;
        self.settings_restored = true;
        true
    }

    fn startup_volume_mode(index: usize) -> Option<StartupVolume> {
        match index {
            0 => Some(StartupVolume::Safe),
            1 => Some(StartupVolume::LastUsed),
            2 => Some(StartupVolume::Fixed),
            _ => None,
        }
    }

    /// Consume one library rebuild request. Repeated clicks coalesce until taken.
    pub fn take_rebuild_library(&mut self) -> bool {
        core::mem::take(&mut self.rebuild_pending)
    }

    fn settings_input(&mut self, event: Event) {
        match (self.page, event) {
            (Page::Settings, Event::Rotate(steps)) => {
                self.setting = offset_index(self.setting, steps, self.settings_len());
                self.rebuild_accepted &= self.setting == self.rebuild_library_setting();
            }
            (Page::Settings, Event::Select) if self.setting == self.rebuild_library_setting() => {
                self.rebuild_pending = true;
                self.rebuild_accepted = true;
            }
            (Page::Settings, Event::Select) if self.setting == self.display_setting() => {
                self.page = Page::DisplaySettings;
            }
            (Page::Settings, Event::Select)
                if self.peq.available && self.setting == EQUALIZER_SETTING =>
            {
                self.enter_equalizer();
            }
            (Page::Settings, Event::Select) => {
                self.setting_edit = self.setting_value();
                self.page = Page::EditSetting;
            }
            (Page::Settings, Event::Back) => {
                self.rebuild_accepted = false;
                self.page = Page::Home;
            }
            (Page::DisplaySettings, Event::Select) => {
                self.setting_edit = usize::from(self.wheel_right);
                self.page = Page::EditWheelPosition;
            }
            (Page::DisplaySettings, Event::Back) => self.page = Page::Settings,
            (Page::EditWheelPosition, Event::Rotate(steps)) => {
                self.setting_edit = offset_index(self.setting_edit, steps, 2);
            }
            (Page::EditWheelPosition, Event::Select) => {
                self.wheel_right = self.setting_edit != 0;
                self.page = Page::DisplaySettings;
            }
            (Page::EditWheelPosition, Event::Back) => self.page = Page::DisplaySettings,
            (Page::EditSetting, Event::Rotate(steps)) => {
                let len = if self.setting == FIXED_VOLUME {
                    101
                } else {
                    SETTINGS[self.setting].1.len()
                };
                self.setting_edit = offset_index(self.setting_edit, steps, len);
            }
            (Page::EditSetting, Event::Select) => {
                match self.setting {
                    0 => self.timeout_index = self.setting_edit,
                    1 => self.auto_power_off_index = self.setting_edit,
                    2 => self.auto_advance_off = self.setting_edit != 0,
                    STARTUP_VOLUME => {
                        self.startup_volume = Self::startup_volume_mode(self.setting_edit).unwrap();
                    }
                    FIXED_VOLUME => self.fixed_volume = self.setting_edit as u8,
                    _ => {
                        self.volume_limit_index = self.setting_edit;
                        self.volume = self.volume.min(self.volume_limit());
                    }
                }
                self.page = Page::Settings;
            }
            (Page::EditSetting, Event::Back) => self.page = Page::Settings,
            _ => (),
        }
    }

    /// Add USB to Home while preserving the current selection.
    pub fn enable_usb(&mut self) {
        if !self.usb.enabled {
            self.home_index += usize::from(self.home_item() == HomeItem::Settings);
            self.usb.enabled = true;
        }
    }

    /// USB function requested by local input. USB Control is the boot default.
    pub fn usb_mode(&self) -> UsbMode {
        self.usb.mode
    }

    /// Take a confirmed menu selection, including a selection of the current mode.
    pub fn take_usb_request(&mut self) -> Option<UsbMode> {
        core::mem::take(&mut self.usb.pending).then_some(self.usb.mode)
    }

    /// Synchronize a change made by firmware, returning from the affected status page.
    pub fn set_usb_mode(&mut self, mode: UsbMode) {
        if self.usb.mode != mode {
            self.usb.mode = mode;
            self.usb.pending = false;
            self.usb.dac_error = None;
            self.usb.status = UsbStatus::Waiting;
            self.usb.meters = None;
            self.volume_ms = 0;
            self.volume_wheel_ms = 0;
            if self.page == Page::UsbStatus {
                self.page = Page::Tool(Tool::Usb);
            }
        }
    }

    /// Display the current state of the requested USB function.
    pub fn set_usb_status(&mut self, mode: UsbMode, status: UsbStatus) {
        if self.usb.mode == mode {
            if mode == UsbMode::Dac && matches!(status, UsbStatus::Error | UsbStatus::Unavailable) {
                self.set_usb_dac_error(UsbDacError::default());
                return;
            }
            self.usb.dac_error = None;
            self.usb.status = status;
        }
    }

    /// Replace stale stream telemetry and consume any outstanding mode selection.
    pub fn set_usb_dac_error(&mut self, error: UsbDacError) {
        if self.usb_dac_open() {
            self.usb.status = UsbStatus::Error;
            self.usb.dac_error = Some(error);
            self.usb.pending = false;
            self.usb.meters = None;
            self.volume_ms = 0;
            self.volume_wheel_ms = 0;
        }
    }

    /// Publish stereo pre-gain PCM peaks at the Now Playing interval (125 ms).
    /// Use `None` when audio stops and `Some([0; 2])` for streaming silence.
    pub fn set_usb_dac_peaks(&mut self, peaks: Option<[u16; 2]>) -> bool {
        if !self.usb_dac_open() || self.usb.dac_error.is_some() {
            return false;
        }

        let changed = if let Some(peaks) = peaks {
            let mut changed = self.usb.meters.is_none();
            let meters = self.usb.meters.get_or_insert_default();
            for (meter, sample) in meters.iter_mut().zip(peaks) {
                let old = meter.pixels();
                let peak = music::meter_peak(sample);
                meter.level = peak.max(meter.level.saturating_sub(4));
                if peak >= meter.hold {
                    meter.hold = peak;
                    meter.hold_samples = 8;
                } else if meter.hold_samples == 0 {
                    meter.hold = meter.level.max(meter.hold.saturating_sub(4));
                } else {
                    meter.hold_samples -= 1;
                }
                changed |= old != meter.pixels();
            }
            changed
        } else {
            self.usb.meters.take().is_some()
        };
        changed && !self.asleep
    }

    pub fn usb_file_busy(&self) -> bool {
        self.usb.mode == UsbMode::File && self.usb.status == UsbStatus::Sharing
    }

    fn usb_dac_open(&self) -> bool {
        self.page == Page::UsbStatus && self.usb.mode == UsbMode::Dac
    }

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
            (Page::UsbStatus, Event::Select) => {
                self.usb.pending |= self.usb.dac_error.is_some_and(|error| error.retry);
            }
            (Page::UsbStatus, Event::Rotate(detents))
                if self.usb_dac_open() && self.usb.dac_error.is_none() =>
            {
                self.adjust_wheel_volume(detents);
            }
            (Page::UsbStatus, Event::Back) if self.usb_file_busy() => {}
            (Page::UsbStatus, Event::Play) if self.usb.mode == UsbMode::File => {}
            (Page::UsbStatus, Event::Back | Event::Play) => {
                self.set_usb_mode(UsbMode::Control);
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

    fn wake_for_input(&mut self, event: Event) -> bool {
        if event == Event::Rotate(0) {
            return false;
        }
        self.idle_ms = 0;
        if self.asleep || event != Event::WheelPress {
            self.nav_scroll_ms = 0;
        }
        if let Some(browser) = &mut self.music.standalone {
            let holding_card =
                self.nano && event == Event::WheelPress && browser.nav_card_visible();
            if self.asleep || !(browser.now_playing || holding_card) {
                browser.scroll_ms = 0;
            }
        }
        !core::mem::take(&mut self.asleep)
    }

    /// Resolve wheel edges before dispatching actions to a host or UI. A press
    /// which woke the display consumes its click, hold and any pressed turns.
    pub fn wheel_input(&mut self, event: Event) -> Option<Event> {
        const WAKING: u8 = u8::MAX;
        match event {
            Event::WheelPress => {
                self.wheel_pressed = true;
                let awake = self.wake_for_input(event);
                self.wheel_preview = if awake { 0 } else { WAKING };
            }
            Event::WheelRelease => {
                self.wheel_pressed = false;
                self.wheel_preview = 0;
            }
            Event::WheelPreview(step) if self.wheel_preview != WAKING => {
                self.wheel_preview = step.min(10);
            }
            Event::WheelClick | Event::WheelHold | Event::Rotate(_)
                if self.wheel_preview == WAKING => {}
            Event::Rotate(0) => return Some(event),
            Event::WheelClick | Event::WheelHold | Event::Rotate(_) => {
                self.wheel_preview = 0;
                return Some(match event {
                    // Keep the logical USB browse and stop commands independent
                    // of the Nano wheel gestures.
                    Event::WheelClick if self.nano && self.music_now_playing() => Event::Play,
                    Event::WheelHold
                        if self.nano
                            && self.music_now_playing()
                            && self.transport() != Some(Transport::Failed) =>
                    {
                        Event::Select
                    }
                    Event::WheelClick => Event::Select,
                    Event::WheelHold => Event::Back,
                    _ => event,
                });
            }
            Event::WheelPreview(_) => {}
            _ => return Some(event),
        }
        None
    }

    /// Apply one input. Play can wake the display and pause running playback.
    pub fn input(&mut self, event: Event) {
        let Some(event) = self.wheel_input(event) else {
            return;
        };
        let awake = self.wake_for_input(event);
        if event == Event::Stop {
            self.stop_music();
            return;
        }
        if !awake {
            if event == Event::Play && self.music.now == Some(Transport::Playing) {
                self.music.pause();
            }
            return;
        }

        match self.page {
            Page::Equalizer => {
                if event == Event::Play {
                    self.equalizer_play();
                } else if self.peq.input(event) {
                    self.page = self.peq_return;
                }
                return;
            }
            Page::Home => {
                match event {
                    Event::Rotate(steps) => {
                        self.home_index = offset_index(self.home_index, steps, self.home_len());
                    }
                    Event::Back if self.show_now_playing() => (),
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
            Page::Settings
            | Page::DisplaySettings
            | Page::EditWheelPosition
            | Page::EditSetting => return self.settings_input(event),
            _ => (),
        }

        if matches!(self.page, Page::Tool(Tool::Usb) | Page::UsbStatus) {
            return self.usb_input(event);
        }

        if self.music_selected() {
            return self.music_input(event);
        }

        if self.page == Page::Tool(Tool::Bench) && event != Event::Export {
            self.clear_bench_elapsed();
        }

        match event {
            Event::Rotate(detents) => self.rotate(detents),
            Event::Select => self.select(),
            Event::Back => {
                self.page = match self.page {
                    Page::TuneWave => Page::Tool(Tool::Waveform),
                    Page::Tools => Page::Home,
                    _ => self.tool_list(),
                };
            }
            Event::Play if self.tool() != Tool::Screen => {
                let signal = self.signal();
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
            Event::Previous => self.preset(false),
            Event::Next => self.preset(true),
            _ => (),
        }
    }

    fn rotate(&mut self, detents: i32) {
        match self.page {
            Page::Tools => {
                self.tools_index = offset_index(self.tools_index, detents, Self::TOOLS_LEN)
            }
            Page::Home
            | Page::Equalizer
            | Page::Settings
            | Page::DisplaySettings
            | Page::EditWheelPosition
            | Page::EditSetting => unreachable!(),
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
            Page::Tool(Tool::Bench) => (),
            Page::Tool(Tool::Music) => unreachable!(),
            Page::Tool(Tool::Usb | Tool::Screen) | Page::UsbStatus => unreachable!(),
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
            Page::Tool(Tool::Usb) | Page::UsbStatus => unreachable!(),
            Page::Tool(Tool::Bench) => self.page = self.tool_list(),
            Page::Tool(Tool::Noise | Tool::Sweep | Tool::Stereo) => {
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

    /// Update the focused Bench Test page from the host's playback clock.
    /// Report zero when output starts and 30,000 ms when it finishes naturally.
    pub fn set_bench_elapsed(&mut self, elapsed_ms: u32) {
        if self.page == Page::Tool(Tool::Bench) {
            if !self.live_tool_paused() && (self.bench_running() || self.bench_elapsed.is_none()) {
                self.idle_ms = 0;
                self.asleep = false;
            }
            self.bench_elapsed = Some(elapsed_ms.min(BENCH_DURATION_MS));
        }
    }

    /// Return the Bench Test page to ready after cancellation or output failure.
    pub fn clear_bench_elapsed(&mut self) {
        self.bench_elapsed = None;
    }

    fn bench_running(&self) -> bool {
        !self.live_tool_paused() && self.bench_elapsed.is_some_and(|ms| ms < BENCH_DURATION_MS)
    }

    /// Time until the next visible change, or None when waiting for input.
    pub fn next_change_ms(&self) -> Option<u32> {
        if self.asleep {
            return None;
        }
        let timeout = TIMEOUTS[self.timeout_index];
        let mut next = u32::MAX;
        if self.page == Page::Equalizer {
            next = self.peq.next_change_ms();
        }
        if timeout != 0 && !self.bench_running() {
            next = next.min(timeout.saturating_sub(self.idle_ms));
        }
        if self.feedback.is_some() {
            next = next.min(self.feedback_ms);
        }
        if self.volume_ms != 0
            && (self.live_tool != LiveTool::Idle || self.music_now_playing() || self.usb_dac_open())
        {
            next = next.min(self.volume_ms);
        }
        (next != u32::MAX).then_some(next)
    }

    /// Advance the inactivity and export feedback timers.
    pub fn tick(&mut self, elapsed_ms: u32) {
        if self.page == Page::Equalizer {
            self.peq.tick(elapsed_ms);
        }
        let timeout = TIMEOUTS[self.timeout_index];
        if timeout != 0 && !self.bench_running() {
            self.idle_ms = self.idle_ms.saturating_add(elapsed_ms);
            self.asleep = self.idle_ms >= timeout;
        }

        let nav_scroll = self.nano && !self.asleep && !self.wheel_pressed;
        let music_card = nav_scroll && self.music_open();
        if nav_scroll
            && matches!(
                self.page,
                Page::Home
                    | Page::Tools
                    | Page::Settings
                    | Page::DisplaySettings
                    | Page::Tool(Tool::Usb)
            )
        {
            self.nav_scroll_ms = self.nav_scroll_ms.saturating_add(elapsed_ms);
        }
        let scroll = !self.asleep && (self.music_now_playing() || self.music_list_visible());
        self.volume_ms = self.volume_ms.saturating_sub(elapsed_ms);
        self.volume_wheel_ms = self.volume_wheel_ms.saturating_sub(elapsed_ms);
        if let Some(browser) = &mut self.music.standalone
            && (scroll || music_card && browser.nav_card_visible())
        {
            browser.scroll_ms = browser.scroll_ms.saturating_add(elapsed_ms);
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
        if !self.music_open() || self.music.standalone.is_none() {
            self.render_hold_preview(frame);
        }
    }

    /// Supply the current library entry name, including its extension.
    pub fn render_with_title(&self, frame: &mut Framebuffer, name: &str) {
        if self.music_open() && !self.asleep && (!self.nano || self.music.standalone.is_some()) {
            display::music(frame, self, name);
            if self.music.standalone.is_none() {
                self.render_hold_preview(frame);
            }
        } else {
            self.render(frame);
        }
    }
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
