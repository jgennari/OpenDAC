use opendac::{
    device_protocol::framebuffer,
    ui::{Event, Framebuffer},
};
use opendac_sim::nano::Nano;
use web_time::{Duration, Instant};

use crate::nano_sound::NanoSound;
use opendac::ui::{
    display::{WheelStage, draw_wheel_hold},
    hold::{Action, FLASH_MS, Gesture, Hold},
};
mod wheel;

#[derive(Clone, Copy)]
pub(crate) enum VirtualInput {
    Button(Event),
    Loader(bool),
    Cancel,
}

const FRAME_INTERVAL: Duration = Duration::from_millis(16);
const QUANTUM: Duration = Duration::from_millis(4);
// Nano::run budgets two 48 MHz board cycles per unit.
const INSTRUCTIONS_PER_QUANTUM: u32 = 96_000;
const BOARD_CYCLES_PER_MS: u64 = 48_000;
// Allow codec setup and media open to proceed without wall-clock pacing until
// the guest first admits PCM. Bound this even if Play does not start a track.
const STARTUP_CYCLES: u64 = 2_000 * BOARD_CYCLES_PER_MS;
const MAX_CATCH_UP: Duration = Duration::from_millis(32);
const QUEUE_TARGET: usize = opendac::SAMPLE_RATE as usize * 225 / 1000;

pub type Media = Vec<(String, Vec<u8>)>;

struct Image {
    name: String,
    bytes: Vec<u8>,
    key: String,
}

trait AudioSink {
    const QUEUE_TARGET: usize;

    fn push_at(&mut self, rate: u32, pcm: Vec<i16>) -> Result<(), String>;
    fn queued(&self) -> usize;
    fn service(&mut self) -> Result<(), String>;
    fn finish(&mut self) -> Result<(), String>;
    fn stop(&mut self);
}

#[cfg(not(target_arch = "wasm32"))]
impl AudioSink for NanoSound {
    const QUEUE_TARGET: usize = QUEUE_TARGET;

    fn push_at(&mut self, rate: u32, pcm: Vec<i16>) -> Result<(), String> {
        self.push_at(rate, pcm)
    }

    fn queued(&self) -> usize {
        self.queued()
    }

    fn service(&mut self) -> Result<(), String> {
        self.service()
    }

    fn finish(&mut self) -> Result<(), String> {
        self.finish()
    }

    fn stop(&mut self) {
        self.stop();
    }
}

struct Engine<S> {
    nano: Nano,
    wheel: wheel::Wheel,
    sound: S,
    audio_enabled: bool,
    next_quantum: Instant,
    feeding: bool,
    transition_until: Option<u64>,
    transport_input: Option<(Event, u64)>,
    halted: bool,
}

impl<S: AudioSink> Engine<S> {
    fn new(mut nano: Nano, now: Instant, sound: S) -> Self {
        nano.set_host_muted(true);
        Self {
            nano,
            wheel: Default::default(),
            sound,
            audio_enabled: false,
            next_quantum: now,
            feeding: false,
            transition_until: None,
            transport_input: None,
            halted: false,
        }
    }

    fn gpio(&mut self, event: Event) {
        if event == Event::Play {
            self.transition_until = if !self.feeding {
                Some(self.nano.cycles() + STARTUP_CYCLES)
            } else {
                None
            };
            self.audio_enabled = true;
            self.nano.set_host_muted(false);
        }
        // Back is a long-press at the GPIO boundary. Track the intent while
        // the guest handles the gesture. Back outside Now Playing can browse
        // without closing the codec.
        if matches!(event, Event::Back | Event::Previous | Event::Next) {
            self.transition_until = None;
        }
        if matches!(
            event,
            Event::Back | Event::WheelPress | Event::Previous | Event::Next
        ) {
            self.transport_input = Some((event, self.nano.cycles()));
        }
        self.nano.input(event);
    }

    fn mute(&mut self) {
        self.sound.stop();
        self.feeding = false;
        self.transition_until = None;
        self.transport_input = None;
        self.audio_enabled = false;
        self.nano.set_host_muted(true);
    }

    fn step(&mut self) -> Result<(), String> {
        self.nano.run(INSTRUCTIONS_PER_QUANTUM).map_err(|error| {
            self.halted = true;
            format!("Firmware halted: {error}")
        })?;
        drop(self.nano.drain_wire());
        let host = self.nano.drain_host();
        let ended = self.nano.take_host_stream_ended();
        if !self.audio_enabled {
            return Ok(());
        }
        // The guest can emit the last admitted samples in the same quantum
        // in which it mutes the codec. Preserve those frames on a natural end.
        let abort = ended
            && self.transport_input.take().is_some_and(|(event, cycle)| {
                let elapsed_ms = self.nano.cycles().saturating_sub(cycle) / BOARD_CYCLES_PER_MS;
                match event {
                    Event::Back | Event::WheelPress => (550..=1500).contains(&elapsed_ms),
                    Event::Previous | Event::Next => (45..=1000).contains(&elapsed_ms),
                    _ => false,
                }
            });
        self.feeding = !ended && !host.is_empty();
        if abort {
            self.sound.stop();
        } else {
            for chunk in host {
                self.sound.push_at(chunk.rate_hz, chunk.pcm)?;
            }
            if ended {
                self.sound.finish()?;
            }
        }
        if abort {
            // With the queue discarded, let the guest finish its timed
            // shutdown and publish the library before pacing idle scans.
            self.transition_until = Some(self.nano.cycles() + 400 * BOARD_CYCLES_PER_MS);
        } else if self.feeding || ended {
            self.transition_until = None;
        }
        Ok(())
    }

    fn pump(&mut self, now: Instant) -> Result<(), String> {
        if self.halted {
            return Ok(());
        }
        self.advance_loader(None);
        if self.wheel.terminal() {
            return Ok(());
        }
        self.sound.service()?;
        self.next_quantum = self
            .next_quantum
            .max(now.checked_sub(MAX_CATCH_UP).unwrap_or(now));
        let budget = now + QUANTUM * 2;
        // Recheck admission between quanta, and yield between pump calls so
        // the runner can dispatch pending input during startup.
        for _ in 0..16 {
            if self
                .transition_until
                .is_some_and(|until| self.nano.cycles() >= until)
            {
                self.transition_until = None;
            }
            if self.feeding {
                if self.sound.queued() >= S::QUEUE_TARGET {
                    self.next_quantum = now + QUANTUM;
                    break;
                }
            } else if self.transition_until.is_none() && now < self.next_quantum {
                break;
            }
            let starting = self.transition_until.is_some();
            self.step()?;
            self.advance_loader(None);
            if self.wheel.terminal() {
                break;
            }
            if starting {
                self.next_quantum = now + QUANTUM;
            } else {
                self.next_quantum = (self.next_quantum + QUANTUM).min(now + QUANTUM);
            }
            if Instant::now() >= budget {
                break;
            }
        }
        Ok(())
    }
}

struct Snapshot {
    overlay: Option<(WheelStage, u8)>,
    pixels: [u8; 512],
    error: Option<String>,
    halted: bool,
}

impl Snapshot {
    fn new(pixels: [u8; 512]) -> Self {
        Self {
            pixels,
            overlay: None,
            error: None,
            halted: false,
        }
    }

    fn update(&mut self, engine: &mut Engine<impl AudioSink>, result: Result<(), String>) {
        if let Err(error) = result {
            engine.mute();
            self.error = Some(if engine.halted {
                error
            } else {
                format!("Audio muted: {error}")
            });
        }
        self.halted = engine.halted;
        self.paint(engine);
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod runner {
    use super::*;
    use std::{
        sync::{Arc, Mutex, mpsc},
        thread,
    };

    enum Command {
        Input(VirtualInput),
        Mute(mpsc::SyncSender<()>),
        #[cfg(test)]
        HostMuted(mpsc::SyncSender<bool>),
        Exit,
    }

    pub(super) struct Runner {
        commands: mpsc::Sender<Command>,
        snapshot: Arc<Mutex<Snapshot>>,
        worker: Option<thread::JoinHandle<()>>,
    }

    impl Runner {
        pub(super) fn start(
            nano: Nano,
            now: Instant,
            pixels: [u8; 512],
            sound: impl FnOnce() -> NanoSound + Send + 'static,
        ) -> Self {
            let (commands, receiver) = mpsc::channel();
            let snapshot = Arc::new(Mutex::new(Snapshot::new(pixels)));
            let output = snapshot.clone();
            let worker = thread::Builder::new()
                .name("nano-clock".into())
                .spawn(move || {
                    let mut engine = Engine::new(nano, now, sound());
                    let mut deadline = Instant::now();
                    loop {
                        match receiver
                            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        {
                            Ok(Command::Input(event)) => engine.input(event),
                            Ok(Command::Mute(done)) => {
                                engine.mute();
                                let _ = done.send(());
                            }
                            #[cfg(test)]
                            Ok(Command::HostMuted(reply)) => {
                                let _ = reply.send(engine.nano.host_muted());
                            }
                            Ok(Command::Exit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                        }
                        let now = Instant::now();
                        if now >= deadline && !engine.halted {
                            let result = engine.pump(now);
                            output.lock().unwrap().update(&mut engine, result);
                            deadline = now + QUANTUM;
                        }
                        if engine.halted {
                            deadline = now + FRAME_INTERVAL;
                        }
                    }
                })
                .expect("start Virtual Nano clock thread");
            Self {
                commands,
                snapshot,
                worker: Some(worker),
            }
        }

        pub(super) fn input(&mut self, event: VirtualInput) {
            let _ = self.commands.send(Command::Input(event));
        }

        pub(super) fn mute(&mut self) {
            let (done, finished) = mpsc::sync_channel(0);
            if self.commands.send(Command::Mute(done)).is_ok() {
                let _ = finished.recv();
            }
        }

        #[cfg(test)]
        pub(super) fn host_muted(&self) -> bool {
            let (reply, value) = mpsc::sync_channel(0);
            self.commands.send(Command::HostMuted(reply)).unwrap();
            value.recv().unwrap()
        }

        pub(super) fn read(&self) -> ([u8; 512], Option<String>, bool) {
            let mut snapshot = self.snapshot.lock().unwrap();
            (snapshot.pixels, snapshot.error.take(), snapshot.halted)
        }
    }

    impl Drop for Runner {
        fn drop(&mut self) {
            let _ = self.commands.send(Command::Exit);
            let _ = self.worker.take().unwrap().join();
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[path = "firmware_worker.rs"]
mod runner;

pub struct Running {
    runner: runner::Runner,
    pub frame: Framebuffer,
    pub steps: i32,
    pixels: [u8; 512],
    next_frame: Option<Instant>,
    audio_enabled: bool,
}

impl Running {
    fn new(image: &[u8], media: &Media, now: Instant) -> Result<Self, String> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let nano = load_nano(image, media.clone())?;
            Ok(Self::with_sound(nano, now, NanoSound::default))
        }
        #[cfg(target_arch = "wasm32")]
        {
            let runner = runner::Runner::start(image, media)?;
            Ok(Self::with_runner(runner, [0; 512], now))
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn with_sound(
        nano: Nano,
        now: Instant,
        sound: impl FnOnce() -> NanoSound + Send + 'static,
    ) -> Self {
        let pixels = *nano.frame();
        let runner = runner::Runner::start(nano, now, pixels, sound);
        Self::with_runner(runner, pixels, now)
    }

    fn with_runner(runner: runner::Runner, pixels: [u8; 512], now: Instant) -> Self {
        Self {
            runner,
            frame: framebuffer(&pixels),
            steps: 0,
            pixels,
            next_frame: Some(now),
            audio_enabled: false,
        }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn with_virtual_audio(
        nano: Nano,
        now: Instant,
    ) -> (Self, crate::nano_sound::TestCallback) {
        let callback = crate::nano_sound::TestCallback::default();
        let sink = callback.clone();
        (Self::with_sound(nano, now, move || sink.sound()), callback)
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.next_frame
    }

    #[cfg(test)]
    pub(crate) fn audio_enabled(&self) -> bool {
        self.audio_enabled
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn host_muted(&self) -> bool {
        self.runner.host_muted()
    }

    pub fn input(&mut self, event: Event) {
        if self.next_frame.is_none() {
            return;
        }
        if let Event::Rotate(steps) = event {
            self.steps = self.steps.wrapping_add(steps);
        }
        self.audio_enabled |= event == Event::Play;
        self.runner.input(VirtualInput::Button(event));
    }

    pub(crate) fn gesture(&mut self, input: VirtualInput) {
        if self.next_frame.is_some() {
            self.runner.input(input);
        }
    }

    pub fn mute(&mut self) {
        self.runner.mute();
        self.audio_enabled = false;
    }

    fn tick(&mut self, now: Instant) -> (bool, Option<String>) {
        if self.next_frame.is_none_or(|frame| now < frame) {
            return (false, None);
        }
        let (pixels, error, halted) = self.runner.read();
        self.next_frame = (!halted).then_some(now + FRAME_INTERVAL);
        let changed = self.pixels != pixels;
        if changed {
            self.frame = framebuffer(&pixels);
            self.pixels = pixels;
        }
        if error.is_some() {
            self.audio_enabled = false;
        }
        (changed || error.is_some(), error)
    }
}

#[derive(Default)]
pub struct Firmware {
    images: Vec<Image>,
    selected: Option<usize>,
    pub running: Option<Running>,
    media: Media,
    error: Option<String>,
}

impl Firmware {
    pub fn register(&mut self, name: String, bytes: Vec<u8>) -> usize {
        use sha2::{Digest, Sha256};
        let key = format!("{:x}", Sha256::digest(&bytes));
        self.images.push(Image { name, bytes, key });
        self.images.len() - 1
    }

    pub fn active_key(&self) -> Option<&str> {
        self.running.as_ref()?;
        Some(&self.images[self.selected?].key)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn add(&mut self, name: String, bytes: Vec<u8>, now: Instant) -> bool {
        if let Some(index) = self
            .images
            .iter()
            .position(|image| image.name == name && image.bytes == bytes)
        {
            return self.select(index, now);
        }
        let index = self.register(name, bytes);
        self.select(index, now)
    }

    #[cfg(target_arch = "wasm32")]
    pub fn active_index(&self) -> Option<usize> {
        self.running.as_ref().and(self.selected)
    }

    #[cfg(target_arch = "wasm32")]
    pub fn media_count(&self) -> usize {
        self.media.len()
    }

    pub fn select(&mut self, index: usize, now: Instant) -> bool {
        let Some(image) = self.images.get(index) else {
            self.fail("No firmware at that position".into());
            return false;
        };
        match Running::new(&image.bytes, &self.media, now) {
            Ok(running) => {
                self.leave();
                self.running = Some(running);
                self.selected = Some(index);
                true
            }
            Err(error) => {
                self.fail(format!("Could not load {}: {error}", image.name));
                false
            }
        }
    }

    pub fn resume(&mut self, now: Instant) -> bool {
        self.selected.is_some_and(|index| self.select(index, now))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn next(&mut self, now: Instant) -> bool {
        if self.images.is_empty() {
            self.fail("No firmware loaded. Press F5 or drop a firmware binary.".into());
            return false;
        }
        let index = if self.running.is_some() {
            self.selected
                .map_or(0, |index| (index + 1) % self.images.len())
        } else {
            self.selected.unwrap_or(0)
        };
        for offset in 0..self.images.len() {
            if self.select((index + offset) % self.images.len(), now) {
                return true;
            }
        }
        false
    }

    pub fn mount(&mut self, media: Media, now: Instant) -> Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        if !media.is_empty() {
            opendac_sim::nano::validate_sd(media.clone())?;
        }
        if self.running.is_some()
            && let Some(index) = self.selected
        {
            let running = Running::new(&self.images[index].bytes, &media, now)?;
            self.leave();
            self.running = Some(running);
        }
        self.media = media;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.error = None;
        }
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn add_media(&mut self, media: Media, now: Instant) -> Result<(), String> {
        let mut merged = self.media.clone();
        for (name, bytes) in media {
            merged.retain(|(existing, _)| existing.to_lowercase() != name.to_lowercase());
            merged.push((name, bytes));
        }
        self.mount(merged, now)
    }

    pub fn leave(&mut self) {
        if let Some(mut running) = self.running.take() {
            running.mute();
        }
        self.error = None;
    }

    pub fn tick(&mut self, now: Instant) -> bool {
        let Some(running) = &mut self.running else {
            return false;
        };
        let (changed, error) = running.tick(now);
        if let Some(error) = error {
            self.fail(error);
        }
        changed
    }

    pub fn fail(&mut self, error: String) {
        #[cfg(not(target_arch = "wasm32"))]
        eprintln!("Virtual Nano: {error}");
        self.error = Some(error);
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn status(&self) -> Option<String> {
        if let Some(running) = &self.running
            && let Some(index) = self.selected
        {
            let name = &self.images[index].name;
            let state = self.error.as_deref().unwrap_or(if running.audio_enabled {
                "Audio enabled"
            } else {
                "Audio muted until Play"
            });
            let media = if self.media.is_empty() {
                String::new()
            } else {
                format!(" · Virtual SD: {} files", self.media.len())
            };
            Some(format!(
                "Virtual Nano · {} of {} · {name} · {state}{media}",
                index + 1,
                self.images.len()
            ))
        } else {
            self.error
                .as_ref()
                .map(|error| format!("Virtual Nano · {error}"))
        }
    }
}

#[cfg(test)]
mod chassis_key_tests {
    use super::*;

    #[test]
    fn key_tracks_bytes_independent_of_image_name() {
        let mut firmware = Firmware::default();
        let a = firmware.register("one.img".into(), vec![1, 2, 3]);
        let b = firmware.register("renamed.bin".into(), vec![1, 2, 3]);
        let c = firmware.register("one.img".into(), vec![1, 2, 4]);
        assert_eq!(firmware.images[a].key, firmware.images[b].key);
        assert_ne!(firmware.images[a].key, firmware.images[c].key);
        assert_eq!(firmware.images[a].key.len(), 64);
    }
}

fn load_nano(image: &[u8], media: Media) -> Result<Nano, String> {
    let mut nano = Nano::load(image)?;
    if !media.is_empty() {
        nano.mount(media)?;
    }
    Ok(nano)
}

#[cfg(not(target_arch = "wasm32"))]
pub mod local {
    use super::Media;
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    fn extension(path: &Path) -> Option<String> {
        path.extension()?.to_str().map(str::to_ascii_lowercase)
    }

    pub const IMAGE_TYPES: &str = "expected .elf, .bin, .candidate, .img or player";

    pub fn is_image(path: &Path) -> bool {
        !path.is_dir()
            && match extension(path).as_deref() {
                Some("elf" | "bin" | "candidate" | "img") => true,
                None => path.file_name().is_some_and(|name| {
                    name == "player" || name == "menu" // cleanup-guard: allow legacy reader
                }),
                _ => false,
            }
    }

    pub fn is_audio(path: &Path) -> bool {
        matches!(extension(path).as_deref(), Some("wav" | "mp3" | "flac"))
    }

    pub fn cli_paths(
        args: impl IntoIterator<Item = std::ffi::OsString>,
    ) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
        let mut args = args.into_iter().peekable();
        let mut images = Vec::new();
        let mut sd = Vec::new();
        while let Some(arg) = args.next() {
            if arg == "--sd" {
                let path = args
                    .next_if(|arg| arg != "--sd" && arg != "--firmware")
                    .ok_or("--sd requires a local folder or audio file")?;
                sd.push(path.into());
            } else if arg != "--firmware" {
                let path = PathBuf::from(arg);
                if !is_image(&path) {
                    return Err(format!("{}: {IMAGE_TYPES}", path.display()));
                }
                images.push(path);
            }
        }
        if images.is_empty() {
            return Err("--firmware requires at least one firmware path".into());
        }
        Ok((images, sd))
    }

    pub fn pick_image(window: &winit::window::Window) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_parent(window)
            .set_title("Open firmware for the Nano emulator")
            .pick_file()
    }

    pub fn read_media(paths: &[PathBuf]) -> Result<Media, String> {
        let mut media = Vec::new();
        for path in paths {
            let base = if path.is_dir() {
                path.as_path()
            } else {
                path.parent().unwrap_or_else(|| Path::new(""))
            };
            collect_media(path, base, &mut media)?;
        }
        Ok(media)
    }

    fn collect_media(path: &Path, base: &Path, media: &mut Media) -> Result<(), String> {
        let describe = |error: std::io::Error| format!("{}: {error}", path.display());
        if path.is_dir() {
            let mut paths = fs::read_dir(path)
                .map_err(describe)?
                .map(|entry| entry.and_then(|entry| Ok((entry.file_type()?, entry.path()))))
                .collect::<Result<Vec<_>, _>>()
                .map_err(describe)?;
            paths.sort_unstable_by(|a, b| a.1.cmp(&b.1));
            for (kind, path) in paths {
                if kind.is_file() || kind.is_dir() {
                    collect_media(&path, base, media)?;
                }
            }
        } else if path.is_file() && is_audio(path) {
            let name = path
                .strip_prefix(base)
                .map_err(|error| format!("{}: {error}", path.display()))?
                .iter()
                .map(|component| component.to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            media.push((name, fs::read(path).map_err(describe)?));
        } else if !path.exists() {
            return Err(format!("{}: no such file or folder", path.display()));
        }
        Ok(())
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    pub(super) fn minimal_firmware() -> Vec<u8> {
        let mut rx = vec![0; 0x404];
        for (index, word) in rx[..0x400].chunks_exact_mut(4).enumerate() {
            let value: u32 = match index {
                0 => 0x0300_4000,
                7 | 8 | 9 | 10 | 13 => 0,
                _ => 0x0305_0401,
            };
            word.copy_from_slice(&value.to_le_bytes());
        }
        rx[0x400..].copy_from_slice(&[0x00, 0xbf, 0xfe, 0xe7]);
        rx
    }

    #[test]
    fn host_mute_gates_until_play_and_resets_on_mute() {
        let nano = Nano::load(&minimal_firmware()).unwrap();
        let mut running = Engine::new(nano, Instant::now(), NanoSound::default());
        assert!(running.nano.host_muted());
        assert!(!running.audio_enabled);
        running.input(VirtualInput::Button(Event::Play));
        assert!(running.audio_enabled);
        assert!(!running.nano.host_muted());
        // Mute is used by focus loss, config switches and fatal exits.
        running.mute();
        assert!(!running.audio_enabled);
        assert!(running.nano.host_muted());
        assert!(running.nano.drain_host().is_empty());
    }
}
