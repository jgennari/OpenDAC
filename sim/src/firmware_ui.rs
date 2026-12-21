use echolab::{
    live::framebuffer,
    ui::{Event, Framebuffer},
};
use echolab_sim::nano::Nano;
use web_time::{Duration, Instant};

use crate::nano_sound::NanoSound;

const FRAME_INTERVAL: Duration = Duration::from_millis(16);
const INSTRUCTIONS_PER_FRAME: u32 = 384_000;

pub type Media = Vec<(String, Vec<u8>)>;

struct Image {
    name: String,
    bytes: Vec<u8>,
}

pub struct Running {
    nano: Nano,
    pub frame: Framebuffer,
    pub steps: i32,
    pixels: [u8; 512],
    next_frame: Option<Instant>,
    sound: NanoSound,
    audio_enabled: bool,
}

impl Running {
    fn new(mut nano: Nano, now: Instant) -> Self {
        let pixels = *nano.frame();
        nano.set_host_muted(true);
        Self {
            nano,
            frame: framebuffer(&pixels),
            steps: 0,
            pixels,
            next_frame: Some(now),
            sound: NanoSound::default(),
            audio_enabled: false,
        }
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.next_frame
    }

    #[cfg(test)]
    pub(crate) fn audio_enabled(&self) -> bool {
        self.audio_enabled
    }

    #[cfg(test)]
    pub(crate) fn host_muted(&self) -> bool {
        self.nano.host_muted()
    }

    pub fn input(&mut self, event: Event) {
        if self.next_frame.is_none() {
            return;
        }
        if let Event::Rotate(steps) = event {
            self.steps = self.steps.wrapping_add(steps);
        }
        if event == Event::Play {
            self.audio_enabled = true;
            self.nano.set_host_muted(false);
        }
        self.nano.input(event);
    }

    pub fn mute(&mut self) {
        self.sound.stop();
        self.audio_enabled = false;
        self.nano.set_host_muted(true);
    }

    fn tick(&mut self, now: Instant) -> (bool, Option<String>) {
        if self.next_frame.is_none_or(|frame| now < frame) {
            return (false, None);
        }
        // Skip missed slices instead of running an unbounded catch-up loop.
        self.next_frame = Some(now + FRAME_INTERVAL);
        let result = self.nano.run(INSTRUCTIONS_PER_FRAME);
        let pixels = *self.nano.frame();
        let changed = self.pixels != pixels;
        if changed {
            self.frame = framebuffer(&pixels);
            self.pixels = pixels;
        }
        // Keep the wire capture drained independently of admitted host PCM.
        let _wire = self.nano.drain();
        let host = self.nano.drain_host();
        let stream_ended = self.nano.take_host_stream_ended();
        if let Err(error) = result {
            self.next_frame = None;
            self.mute();
            return (true, Some(format!("Firmware halted: {error}")));
        }
        if stream_ended {
            // Stop/Back/EOF closed codec admission: reset the host stream
            // and resampler for a clean restart.
            self.sound.stop();
        } else if self.audio_enabled {
            for chunk in host {
                if chunk.pcm.is_empty() {
                    continue;
                }
                if let Err(error) = self.sound.push_at(chunk.rate_hz, chunk.pcm) {
                    self.mute();
                    return (true, Some(format!("Audio muted: {error}")));
                }
            }
        }
        (changed, None)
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
        self.images.push(Image { name, bytes });
        self.images.len() - 1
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
        match self.boot(image) {
            Ok(nano) => {
                self.leave();
                self.running = Some(Running::new(nano, now));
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

    fn boot(&self, image: &Image) -> Result<Nano, String> {
        let mut nano = Nano::load(&image.bytes)?;
        if !self.media.is_empty() {
            nano.mount(self.media.clone())?;
        }
        Ok(nano)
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
        if self.running.is_none() && !media.is_empty() {
            echolab_sim::nano::validate_sd(media.clone())?;
        }
        if self.running.is_some()
            && let Some(index) = self.selected
        {
            let mut nano = Nano::load(&self.images[index].bytes)?;
            if !media.is_empty() {
                nano.mount(media.clone())?;
            }
            self.leave();
            self.running = Some(Running::new(nano, now));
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

    pub fn is_image(path: &Path) -> bool {
        !path.is_dir()
            && match extension(path).as_deref() {
                Some("elf" | "bin" | "candidate") => true,
                None => path.file_name().is_some_and(|name| name == "menu"),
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
                    return Err(format!(
                        "{}: expected .elf, .bin, .candidate or menu",
                        path.display()
                    ));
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
            .set_title("Open Nano firmware")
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

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_firmware() -> Vec<u8> {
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
        let mut running = Running::new(nano, Instant::now());
        assert!(running.nano.host_muted());
        assert!(!running.audio_enabled);
        running.input(Event::Play);
        assert!(running.audio_enabled);
        assert!(!running.nano.host_muted());
        // Mute is used by focus loss, config switches and fatal exits.
        running.mute();
        assert!(!running.audio_enabled);
        assert!(running.nano.host_muted());
        assert!(running.nano.drain_host().is_empty());
    }
}
