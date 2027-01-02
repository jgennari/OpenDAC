//! The host supplies one sorted directory at a time, with folders first.
//! Paths, file names and audio buffers stay out of the shared state.
use super::{Event, Page, Tool, Ui, offset_index};

const VOLUME_WHEEL_WINDOW_MS: u32 = 100;
const VOLUME_WHEEL_MAX_STEP: i8 = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Directory {
    #[default]
    Missing,
    Unreadable,
    Reading,
    Unavailable,
    TooDeep,
    TooLarge,
    Loaded {
        folders: u16,
        tracks: u16,
    },
}

impl Directory {
    pub(super) fn can_retry(self) -> bool {
        matches!(self, Self::Missing | Self::Unreadable)
    }

    pub(super) fn len(self) -> usize {
        match self {
            Self::Loaded { folders, tracks } => usize::from(folders) + usize::from(tracks),
            _ => 0,
        }
    }

    pub(super) fn folders(self) -> usize {
        match self {
            Self::Loaded { folders, .. } => usize::from(folders),
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicCommand {
    Enter(usize),
    Up,
    Start(usize),
    Pause,
    Resume,
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Ready,
    Playing,
    Paused,
    Finished,
    Failed,
}

#[derive(Default)]
pub(super) struct Music {
    pub directory: Directory,
    pub index: usize,
    pub now: Option<Transport>,
    pub nested: bool,
    pending: Option<MusicCommand>,
    pub standalone: Option<Browser>,
}

pub(super) fn scroll_step(elapsed_ms: u32) -> u32 {
    elapsed_ms.saturating_sub(750 - 32) / 32
}

impl Ui {
    /// Switch to a newly supplied library. The host must release any old audio.
    pub fn open_music(&mut self, directory: Directory) {
        self.asleep = false;
        self.idle_ms = 0;
        self.feedback = None;
        self.home_index = Tool::Music as usize;
        self.page = Page::Tool(Tool::Music);
        self.music = Music::default();
        self.set_directory(directory, false, 0);
    }

    /// Supply the result of Enter or Up, including errors and the restored cursor.
    pub fn set_directory(&mut self, directory: Directory, nested: bool, index: usize) {
        if let Some(browser) = &self.music.standalone {
            return self.set_music_directory(directory, nested, index, browser.list);
        }
        self.music = Music {
            directory,
            nested,
            index: index.min(directory.len().saturating_sub(1)),
            ..Music::default()
        };
    }

    /// Music is highlighted on Home or is the open tool.
    pub fn music_selected(&self) -> bool {
        self.tool() == Tool::Music
    }

    /// The Music screen is open, including when its display is asleep.
    pub fn music_open(&self) -> bool {
        self.page == Page::Tool(Tool::Music)
    }

    pub fn music_index(&self) -> usize {
        self.music.index
    }

    pub(super) fn stop_music(&mut self) {
        if let Some(mut browser) = self.music.standalone.take() {
            if browser.queue.is_some() {
                browser.stop(&mut self.music);
                self.volume_wheel_ms = 0;
            }
            self.music.standalone = Some(browser);
        }
    }

    pub(super) fn equalizer_play(&mut self) {
        if let Some(mut browser) = self.music.standalone.take() {
            if browser.queue.is_some() {
                browser.now_input(&mut self.music, Event::Play);
            }
            self.music.standalone = Some(browser);
        }
    }

    /// The playback session, including while browsing in standalone mode.
    pub fn transport(&self) -> Option<Transport> {
        self.music.now
    }

    pub fn music_status(&mut self, status: Transport) {
        if let Some(mut browser) = self.music.standalone.take() {
            browser.report_status(&mut self.music, status, !self.auto_advance_off);
            if !browser.now_playing {
                self.volume_wheel_ms = 0;
            }
            self.music.standalone = Some(browser);
        } else if self.music.now.is_some() {
            self.music.now = Some(status);
        }
    }

    /// Consume after each input, before processing the next event.
    pub fn take_music(&mut self) -> Option<MusicCommand> {
        self.music.pending.take()
    }

    pub(super) fn music_input(&mut self, event: Event) {
        use Event::*;
        use MusicCommand as Cmd;
        use Transport::*;
        if self.page == Page::Home {
            if matches!(event, Select | Play) {
                self.page = Page::Tool(Tool::Music);
                self.feedback = None;
            }
            return;
        }
        if self.music.standalone.is_some() {
            if let Rotate(detents) = event
                && self.music_now_playing()
            {
                self.adjust_wheel_volume(detents);
            } else {
                self.volume_wheel_ms = 0;
                if self.music.standalone_input(event, self.nano) {
                    self.page = Page::Home;
                }
            }
            return;
        }
        if self.nano {
            if event == Back {
                self.page = Page::Home;
            }
            return;
        }
        let m = &mut self.music;
        let len = m.directory.len();
        let folder = m.index < m.directory.folders();
        match event {
            Back if m.now.is_some() => {
                m.now = None;
                m.pending = Some(Cmd::Stop);
            }
            Back if m.nested => m.pending = Some(Cmd::Up),
            Back => self.page = Page::Home,
            _ if len == 0 => (),
            Rotate(n) if m.now.is_none() => m.index = offset_index(m.index, n, len),
            Previous | Next => {
                let step = if event == Next { 1 } else { -1 };
                let first = m.directory.folders();
                let index = if m.now.is_none() {
                    offset_index(m.index, step, len)
                } else if event == Previous && m.index == first {
                    len - 1
                } else if event == Next && m.index == len - 1 {
                    first
                } else {
                    offset_index(m.index, step, len)
                };
                if index == m.index {
                    return;
                }
                m.index = index;
                match m.now {
                    Some(Playing) => m.pending = Some(Cmd::Start(index)),
                    Some(_) => {
                        m.now = Some(Ready);
                        m.pending = Some(Cmd::Stop);
                    }
                    None => (),
                }
            }
            Select if folder => m.pending = Some(Cmd::Enter(m.index)),
            Select if m.now.is_none() => m.now = Some(Ready),
            Play | Select if !folder => {
                let (command, status) = match m.now {
                    Some(Playing) => (Cmd::Pause, Paused),
                    Some(Paused) => (Cmd::Resume, Playing),
                    _ => (Cmd::Start(m.index), Playing),
                };
                m.now = Some(status);
                m.pending = Some(command);
            }
            _ => (),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LibraryView {
    #[default]
    Folders,
    Artists,
    Albums,
    AllTracks,
}

impl LibraryView {
    fn cards(nano: bool) -> &'static [Self] {
        if nano {
            &[Self::Folders, Self::Artists, Self::Albums]
        } else {
            &[Self::Folders, Self::AllTracks, Self::Artists, Self::Albums]
        }
    }

    pub(super) fn card_count(nano: bool) -> usize {
        Self::cards(nano).len()
    }

    // Share the checked lookup across rendering, navigation and remount on the Nano.
    #[inline(never)]
    pub(super) fn card(nano: bool, index: usize) -> Self {
        Self::cards(nano)[index]
    }

    pub(super) fn label(self, nano: bool) -> &'static [u8] {
        match self {
            Self::Folders if nano => b"FILES",
            Self::Folders => b"FOLDERS",
            Self::Artists => b"ARTISTS",
            Self::Albums => b"ALBUMS",
            Self::AllTracks => b"FILES",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryCommand {
    Open(LibraryView),
    Retry,
    Restore(u32, usize),
}

/// Format identified by the playback backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicFormat {
    Flac16,
    Flac24,
    Mp3,
    /// The player's supported 48 kHz, 16-bit stereo PCM WAVE format.
    WavPcm16Stereo48k,
}

#[derive(Clone, Copy)]
struct Queue {
    root_index: usize,
    list: u32,
    directory: Directory,
    index: usize,
    needs_start: bool,
}

pub(super) struct Browser {
    pub root: bool,
    pub source: bool,
    pub internal_enabled: bool,
    pub internal: bool,
    pub source_index: bool,
    pub root_index: usize,
    pub card: Directory,
    reopen: bool,
    pub interrupted: bool,
    queue: Option<Queue>,
    pub now_playing: bool,
    pub scroll_ms: u32,
    pub meters: [u8; 2],
    pub progress: Option<(u32, u32)>,
    pub format: Option<MusicFormat>,
    list: u32,
    pub active_index: Option<usize>,
    top: i32,
    start_from_browser: bool,
    pending: Option<LibraryCommand>,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            root: true,
            source: false,
            internal_enabled: false,
            internal: false,
            source_index: false,
            root_index: 0,
            card: Directory::Missing,
            reopen: false,
            interrupted: false,
            queue: None,
            now_playing: false,
            scroll_ms: 0,
            meters: [0; 2],
            progress: None,
            format: None,
            list: 0,
            active_index: None,
            top: 0,
            start_from_browser: false,
            pending: None,
        }
    }
}

impl Ui {
    /// Attach the library command interface without opening Music or requesting audio.
    /// Call during host setup, before supplying mount status. Repeated calls preserve
    /// the browser cursor, playback session, and volume.
    pub fn enable_music(&mut self) {
        if self.music.standalone.is_none() {
            self.music = Music {
                standalone: Some(Browser::default()),
                ..Music::default()
            };
            if !self.settings_restored {
                self.quiet_music_start();
            }
        }
    }

    /// Boot silently into the standalone library, with Folders highlighted.
    pub fn standalone() -> Self {
        let mut ui = Self::default();
        ui.enable_music();
        ui.page = Page::Tool(Tool::Music);
        ui
    }

    /// Show SD Card and Internal Storage under Nano Files.
    pub fn enable_internal_storage(&mut self) {
        if self.nano {
            self.enable_music();
            if let Some(browser) = self.music.standalone.as_mut() {
                browser.internal_enabled = true;
            }
        }
    }

    pub fn music_internal(&self) -> bool {
        self.music.standalone.as_ref().is_some_and(|b| b.internal)
    }

    pub fn take_library(&mut self) -> Option<LibraryCommand> {
        self.music.standalone.as_mut()?.pending.take()
    }

    /// Update the mount status. Losing a usable card invalidates its listings and queue.
    pub fn set_card_status(&mut self, directory: Directory) {
        let Some(browser) = &mut self.music.standalone else {
            return;
        };
        if matches!(directory, Directory::Loaded { .. }) {
            browser.interrupted = false;
        }
        if !matches!(directory, Directory::Loaded { .. }) {
            browser.interrupted |= browser.queue.is_some();
            browser.reopen |= !browser.root;
            if let Some(queue) = browser.queue.take() {
                if browser.now_playing {
                    browser.reopen = true;
                    browser.root_index = queue.root_index;
                }
                self.music.pending = Some(MusicCommand::Stop);
            } else if self.music.pending != Some(MusicCommand::Stop) {
                self.music.pending = None;
            }
            self.music.now = None;
            self.music.directory = directory;
            self.music.index = 0;
            self.music.nested = false;
            browser.source &= browser.root;
            browser.root = true;
            browser.now_playing = false;
            self.volume_wheel_ms = 0;
            browser.active_index = None;
            browser.top = 0;
            browser.start_from_browser = false;
            if self.live_tool == super::LiveTool::Idle {
                self.volume_ms = 0;
            }
            browser.progress = None;
            browser.format = None;
            browser.pending = None;
        } else if core::mem::take(&mut browser.reopen) {
            browser.pending = Some(LibraryCommand::Open(LibraryView::card(
                self.nano,
                browser.root_index,
            )));
        }
        let showing_card = browser.nav_card_visible();
        browser.card = directory;
        if self.nano && !showing_card && browser.nav_card_visible() {
            browser.scroll_ms = 0;
        }
    }

    /// Publish a listing and cursor. Use a stable ID for each list and its playback order.
    pub fn set_music_directory(
        &mut self,
        directory: Directory,
        nested: bool,
        index: usize,
        list: u32,
    ) {
        let Some(browser) = &mut self.music.standalone else {
            self.set_directory(directory, nested, index);
            return;
        };
        if browser.root || browser.list != list {
            browser.top = 0;
        }
        browser.root = false;
        browser.scroll_ms = 0;
        browser.list = list;
        browser.active_index = browser
            .queue
            .filter(|queue| {
                queue.list == list && (directory.folders()..directory.len()).contains(&queue.index)
            })
            .map(|q| q.index);
        self.music.directory = directory;
        self.music.nested = nested;
        self.music.index = index.min(directory.len().saturating_sub(1));
        browser.follow_cursor(self.music.index, directory.len());
    }

    /// First of the three displayed rows, relative to the current storage window.
    pub fn music_viewport_start(&self) -> i32 {
        self.music
            .standalone
            .as_ref()
            .map_or(0, |browser| browser.top)
    }

    /// Place the cursor in the viewport after crossing a storage window boundary.
    pub fn set_music_viewport_focus(&mut self, row: usize) {
        if let Some(browser) = &mut self.music.standalone {
            browser.top = self.music.index as i32 - row.min(2) as i32;
        }
    }

    /// Override the active track's position in the visible listing, including aliases.
    pub fn set_music_active_index(&mut self, index: Option<usize>) {
        if let Some(browser) = &mut self.music.standalone {
            browser.active_index = index.filter(|&i| {
                (self.music.directory.folders()..self.music.directory.len()).contains(&i)
                    && browser.queue.is_some()
            });
        }
    }

    /// True for a Start that selects a new list from the browser.
    pub fn music_start_from_browser(&self) -> bool {
        self.music
            .standalone
            .as_ref()
            .is_none_or(|b| b.start_from_browser)
    }

    /// Natural successor in the captured queue, independent of the visible page.
    pub fn music_successor(&self) -> Option<usize> {
        let queue = self.music.standalone.as_ref()?.queue?;
        let next = queue.index + 1;
        (!self.auto_advance_off && !queue.needs_start && next < queue.directory.len())
            .then_some(next)
    }

    /// Track position in the list captured at playback start.
    pub fn music_playing_index(&self) -> Option<usize> {
        match &self.music.standalone {
            Some(browser) => browser.queue.map(|q| q.index),
            None => self.music.now.map(|_| self.music.index),
        }
    }

    pub fn music_now_playing(&self) -> bool {
        self.music_open()
            && self
                .music
                .standalone
                .as_ref()
                .map_or(self.music.now.is_some(), |b| b.now_playing)
    }

    /// Pages that allow the music session to keep using the audio output.
    pub fn music_playback_open(&self) -> bool {
        matches!(
            self.page,
            Page::Home
                | Page::Equalizer
                | Page::Tool(Tool::Music)
                | Page::Settings
                | Page::DisplaySettings
                | Page::EditWheelPosition
                | Page::EditSetting
        )
    }

    pub(super) fn show_now_playing(&mut self) -> bool {
        let Some(browser) = &mut self.music.standalone else {
            return false;
        };
        if browser.queue.is_none() {
            return false;
        }
        browser.now_playing = true;
        browser.scroll_ms = 0;
        self.page = Page::Tool(Tool::Music);
        true
    }

    /// Stage multi-band Home, Settings, editor and Library updates offscreen.
    /// Keep time-sensitive Now Playing telemetry on the sparse update path.
    pub fn stage_navigation(&self) -> bool {
        !self.asleep
            && matches!(
                self.page,
                Page::Home
                    | Page::Equalizer
                    | Page::Settings
                    | Page::DisplaySettings
                    | Page::EditWheelPosition
                    | Page::EditSetting
                    | Page::Tool(Tool::Music)
            )
            && !self.music_now_playing()
    }

    /// Live frequency glyphs can span multiple OLED pages.
    pub fn stage_live_frequency(&self) -> bool {
        matches!(
            self.page,
            Page::Tool(Tool::Tone | Tool::Notes) | Page::TuneWave
        )
    }

    pub fn music_list_visible(&self) -> bool {
        !self.asleep && self.music.directory.len() != 0 && self.music_list_open()
    }

    pub fn music_list_open(&self) -> bool {
        self.music_open()
            && self
                .music
                .standalone
                .as_ref()
                .is_some_and(Browser::list_open)
    }

    /// Zero selects the compact label. After 750 ms, step one reveals the
    /// start of the full title and each further step shifts it one pixel.
    pub fn music_scroll_step(&self) -> u32 {
        self.music
            .standalone
            .as_ref()
            .map_or(0, |browser| scroll_step(browser.scroll_ms))
    }

    /// Selected music volume in percent, bounded by the current volume limit.
    pub fn music_volume(&self) -> u8 {
        self.volume
    }

    /// Cap signal tools at the quiet startup level.
    pub fn quiet_music_start(&mut self) {
        if self.music.standalone.is_some() {
            self.volume = self.volume.min(super::SAFE_VOLUME);
            self.volume_wheel_ms = 0;
        }
    }

    pub(super) fn adjust_wheel_volume(&mut self, detents: i32) {
        let detents = detents.saturating_neg();
        // A batch carries no timing for its individual detents.
        if !matches!(detents, -1 | 1) {
            self.volume_wheel_ms = 0;
            self.adjust_volume(detents);
            return;
        }

        let direction = detents as i8;
        let step = if self.volume_wheel_ms != 0 && self.volume_wheel_step.signum() == direction {
            (self.volume_wheel_step.abs() + 1).min(VOLUME_WHEEL_MAX_STEP)
        } else {
            1
        };
        self.volume_wheel_ms = VOLUME_WHEEL_WINDOW_MS;
        self.volume_wheel_step = direction * step;
        self.adjust_volume(i32::from(self.volume_wheel_step));
    }

    pub(super) fn adjust_volume(&mut self, detents: i32) {
        let volume = (i32::from(self.volume).saturating_add(detents))
            .clamp(0, i32::from(self.volume_limit()));
        self.volume = volume as u8;
        self.volume_ms = super::VOLUME_FEEDBACK_MS;
    }

    /// Stereo pre-volume digital peaks. Square-root scale with immediate
    /// attack and four pixels of release per 125 ms sample.
    pub fn set_music_peaks(&mut self, peaks: [u16; 2]) -> bool {
        let visible =
            self.music_now_playing() && !self.asleep && self.music.now == Some(Transport::Playing);
        let Some(browser) = self.music.standalone.as_mut() else {
            return false;
        };
        let old = browser.meters;
        for (level, sample) in browser.meters.iter_mut().zip(peaks) {
            *level = if visible {
                meter_peak(sample).max(level.saturating_sub(4))
            } else {
                0
            };
        }
        visible && old != browser.meters
    }

    /// Publish the format of the current track once playback is prepared.
    pub fn set_music_format(&mut self, format: MusicFormat) {
        if let Some(browser) = &mut self.music.standalone {
            browser.format = Some(format);
        }
    }

    /// Publish output timing and report whether Now Playing needs a redraw.
    /// Zero duration means the total is unknown. Discard reports for replaced tracks.
    pub fn set_music_progress(&mut self, elapsed_ms: u32, duration_ms: u32) -> bool {
        let now_playing = self.music_now_playing();
        let visible_list = self.music_list_visible();
        let awake = !self.asleep;
        if let Some(browser) = &mut self.music.standalone
            && browser.queue.is_some_and(|queue| !queue.needs_start)
            && matches!(self.music.now, Some(Transport::Playing | Transport::Paused))
        {
            let elapsed = if duration_ms == 0 {
                elapsed_ms
            } else {
                elapsed_ms.min(duration_ms)
            };
            let previous = browser.progress.replace((elapsed, duration_ms));
            return awake
                && if now_playing {
                    previous.is_none_or(|(old_elapsed, old_duration)| {
                        old_duration != duration_ms
                            || progress_pixels(old_elapsed, old_duration, 119)
                                != progress_pixels(elapsed, duration_ms, 119)
                            || old_elapsed / 1000 != elapsed / 1000
                    })
                } else {
                    let (old_elapsed, old_duration) = previous.unwrap_or_default();
                    visible_list
                        && progress_pixels(old_elapsed, old_duration, 128)
                            != progress_pixels(elapsed, duration_ms, 128)
                };
        }
        false
    }
}

pub(super) fn progress_pixels(elapsed: u32, duration: u32, width: usize) -> usize {
    if duration == 0 {
        return 0;
    }
    ((u64::from(elapsed.min(duration)) * width as u64 + u64::from(duration / 2))
        / u64::from(duration)) as usize
}

pub(super) fn meter_peak(sample: u16) -> u8 {
    (u32::from(sample.min(32768)) * 3600 / 32768).isqrt() as u8
}

impl Browser {
    pub(super) fn can_skip(&self) -> bool {
        self.queue
            .is_some_and(|q| q.directory.len() - q.directory.folders() > 1)
    }
    fn follow_cursor(&mut self, index: usize, len: usize) {
        // Retain cached neighbors across a storage window boundary.
        let last_top = len as i32 - 3;
        let lower = self.top.min(0);
        let upper = if self.top < 0 {
            last_top.max(lower)
        } else {
            self.top.max(last_top)
        };
        self.top = if self.top > last_top && self.top > 0 {
            self.top.min(index as i32)
        } else {
            (index as i32 - 1).clamp(lower, upper)
        };
    }

    pub(super) fn nav_card_visible(&self) -> bool {
        self.root
            && !self.source
            && !self.now_playing
            && matches!(self.card, Directory::Loaded { .. })
    }

    pub(super) fn list_open(&self) -> bool {
        !self.root && !self.now_playing
    }

    fn start_queue_track(&mut self, pending: &mut Option<MusicCommand>) {
        let queue = self.queue.as_mut().unwrap();
        self.meters = [0; 2];
        queue.needs_start = false;
        self.progress = None;
        self.format = None;
        self.scroll_ms = 0;
        *pending = Some(MusicCommand::Start(queue.index));
    }

    fn step(&mut self, music: &mut Music, index: usize) {
        let queue = self.queue.as_mut().unwrap();
        queue.index = index;
        self.active_index = (!self.root && self.list == queue.list).then_some(index);
        self.start_from_browser = false;
        if music.now == Some(Transport::Paused) {
            self.progress = None;
            self.format = None;
            self.scroll_ms = 0;
            queue.needs_start = true;
            music.pending = Some(MusicCommand::Stop);
        } else {
            self.start_queue_track(&mut music.pending);
            music.now = Some(Transport::Playing);
        }
    }

    fn stop(&mut self, music: &mut Music) {
        let queue = self.queue.take().unwrap();
        music.pending = Some(MusicCommand::Stop);
        music.now = None;
        self.now_playing = false;
        self.progress = None;
        let active_index = self.active_index.take();
        self.root_index = queue.root_index;
        if !self.root
            && self.list == queue.list
            && let Some(index) = active_index
        {
            music.index = index;
            self.follow_cursor(index, music.directory.len());
        } else {
            self.pending = Some(LibraryCommand::Restore(queue.list, queue.index));
        }
    }

    fn report_status(&mut self, music: &mut Music, status: Transport, advance: bool) {
        let Some(queue) = self.queue else {
            return;
        };
        if status != Transport::Finished {
            music.now = Some(status);
            if status == Transport::Failed {
                self.now_playing = true;
                music.pending = None;
            }
            if !matches!(status, Transport::Playing | Transport::Paused) {
                self.progress = None;
            }
            return;
        }
        if queue.needs_start || !matches!(music.now, Some(Transport::Playing | Transport::Paused)) {
            return;
        }
        let next = queue.index + 1;
        if advance && next < queue.directory.len() {
            self.step(music, next);
        } else if self.now_playing {
            self.stop(music);
        } else {
            music.pending = Some(MusicCommand::Stop);
            music.now = None;
            self.queue = None;
            self.active_index = None;
            self.progress = None;
        }
    }

    fn now_input(&mut self, music: &mut Music, event: Event) {
        let queue = self.queue.unwrap();
        match event {
            Event::Select if music.now != Some(Transport::Failed) => self.now_playing = false,
            Event::Back => self.stop(music),
            Event::Play => match music.now {
                Some(Transport::Failed) => (),
                Some(Transport::Playing) => music.pause(),
                Some(Transport::Paused) if !queue.needs_start => {
                    music.pending = Some(MusicCommand::Resume);
                    music.now = Some(Transport::Playing);
                }
                _ => {
                    self.start_from_browser = false;
                    self.start_queue_track(&mut music.pending);
                    music.now = Some(Transport::Playing);
                }
            },
            Event::Previous | Event::Next => {
                let first = queue.directory.folders();
                let len = queue.directory.len();
                let index = match event {
                    Event::Next if queue.index + 1 == len => first,
                    Event::Previous if queue.index == first => len - 1,
                    Event::Next => queue.index + 1,
                    _ => queue.index - 1,
                };
                if index != queue.index {
                    self.step(music, index);
                }
            }
            _ => (),
        }
    }

    fn root_input(&mut self, event: Event, nano: bool) -> bool {
        let has_card = matches!(self.card, Directory::Loaded { .. });
        let len = LibraryView::card_count(nano);
        if self.source && nano && self.internal_enabled {
            match event {
                Event::Back => self.source = false,
                Event::Rotate(n) if n != 0 => self.source_index = n > 0,
                Event::Previous => self.source_index = false,
                Event::Next => self.source_index = true,
                Event::Select | Event::Play => {
                    self.source = false;
                    if self.internal != self.source_index {
                        self.internal = self.source_index;
                        self.card = Directory::Reading;
                        self.reopen = true;
                        self.pending = Some(LibraryCommand::Retry);
                    } else if self.card.can_retry() {
                        self.reopen = true;
                        self.pending = Some(LibraryCommand::Retry);
                    } else {
                        self.pending = Some(LibraryCommand::Open(LibraryView::Folders));
                    }
                }
                _ => (),
            }
            return false;
        }
        match event {
            Event::Back if !has_card => {
                self.reopen = false;
                if !self.source {
                    return self.queue.is_none();
                }
                self.source = false;
            }
            Event::Back if self.source => self.source = false,
            Event::Back => return true,
            Event::Select
                if !self.source && self.root_index == 0 && (!nano || self.internal_enabled) =>
            {
                self.source_index = self.internal;
                self.source = true;
            }
            _ if self.card == Directory::Reading => (),
            Event::Select | Event::Play
                if self.card.can_retry() && (event == Event::Select || !nano) =>
            {
                self.reopen |= nano;
                self.pending = Some(LibraryCommand::Retry);
            }
            Event::Select if has_card => {
                self.pending = Some(LibraryCommand::Open(LibraryView::card(
                    nano,
                    self.root_index,
                )));
            }
            _ if self.source => (),
            Event::Rotate(n) => self.move_root(n, len),
            Event::Previous => self.move_root(-1, len),
            Event::Next => self.move_root(1, len),
            _ => (),
        }
        false
    }

    fn move_root(&mut self, detents: i32, len: usize) {
        let index = offset_index(self.root_index, detents, len);
        if index != self.root_index {
            self.reopen = false;
            self.root_index = index;
        }
    }

    fn list_input(&mut self, music: &mut Music, event: Event, sole_sd: bool) {
        let len = music.directory.len();
        match event {
            Event::Back if music.nested => music.pending = Some(MusicCommand::Up),
            Event::Back => {
                self.root = true;
                self.source = (!sole_sd || self.internal_enabled) && self.root_index == 0;
            }
            Event::Select if len == 0 => {
                if self.queue.is_none() && music.directory.can_retry() {
                    self.reopen = true;
                    self.pending = Some(LibraryCommand::Retry);
                }
            }
            _ if len == 0 => (),
            Event::Rotate(n) => music.index = offset_index(music.index, n, len),
            Event::Previous => music.index = offset_index(music.index, -1, len),
            Event::Next => music.index = offset_index(music.index, 1, len),
            Event::Select if music.index < music.directory.folders() => {
                music.pending = Some(MusicCommand::Enter(music.index));
            }
            Event::Select | Event::Play if music.index >= music.directory.folders() => {
                self.now_playing = true;
                if self.queue.is_some() && self.active_index == Some(music.index) {
                    return;
                }
                self.queue = Some(Queue {
                    root_index: self.root_index,
                    list: self.list,
                    directory: music.directory,
                    index: music.index,
                    needs_start: false,
                });
                self.active_index = Some(music.index);
                self.start_from_browser = true;
                self.start_queue_track(&mut music.pending);
                music.now = Some(Transport::Playing);
            }
            _ => (),
        }
        self.follow_cursor(music.index, music.directory.len());
    }
}

impl Music {
    pub(super) fn pause(&mut self) {
        self.now = Some(Transport::Paused);
        self.pending = Some(MusicCommand::Pause);
    }
    fn standalone_input(&mut self, event: Event, nano: bool) -> bool {
        let mut browser = self.standalone.take().unwrap();
        let mut home = false;
        if browser.now_playing {
            browser.now_input(self, event);
        } else if event == Event::Play && browser.queue.is_some() {
            browser.now_playing = true;
        } else if browser.root {
            home = browser.root_input(event, nano);
        } else {
            browser.list_input(self, event, nano);
        }
        self.standalone = Some(browser);
        home
    }
}
