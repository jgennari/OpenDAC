//! Signal playback state shared by the interactive and headless simulator.
use echolab::signal::Signal;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Stopped,
    Playing,
    Paused,
    Failed,
}

pub trait Sound: Sized {
    fn start(signal: Signal) -> Result<Self, String>;
    fn retune(&self, hz: u32);
    fn playing(&self) -> Result<bool, String>;
    fn stop(&self);
}

pub enum Player<S: Sound> {
    Stopped,
    Playing(S),
    Failed,
}

impl<S: Sound> Player<S> {
    pub fn state(&self) -> State {
        match self {
            Self::Stopped => State::Stopped,
            Self::Playing(_) => State::Playing,
            Self::Failed => State::Failed,
        }
    }

    pub fn toggle(&mut self, signal: Signal) {
        if matches!(self, Self::Playing(_)) {
            self.stop();
            return;
        }
        *self = match S::start(signal) {
            Ok(sound) => Self::Playing(sound),
            Err(error) => {
                eprintln!("Cannot play signal: {error}");
                Self::Failed
            }
        };
    }

    pub fn stop(&mut self) {
        if let Self::Playing(sound) = self {
            sound.stop();
        }
        *self = Self::Stopped;
    }

    pub fn finished(&mut self) -> bool {
        let Self::Playing(sound) = self else {
            return false;
        };
        *self = match sound.playing() {
            Ok(true) => return false,
            Ok(false) => Self::Stopped,
            Err(error) => {
                eprintln!("Audio output failed: {error}");
                Self::Failed
            }
        };
        true
    }
}

/// No audio APIs are available to the snapshot and OLED commands.
#[cfg(not(target_arch = "wasm32"))]
pub enum Silent {}

#[cfg(not(target_arch = "wasm32"))]
impl Sound for Silent {
    fn start(_: Signal) -> Result<Self, String> {
        Err("Audio output unavailable in this mode".into())
    }
    fn retune(&self, _: u32) {
        match *self {}
    }
    fn playing(&self) -> Result<bool, String> {
        match *self {}
    }
    fn stop(&self) {
        match *self {}
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "windows",
    target_arch = "wasm32"
)))]
pub type DesktopSound = Silent;

#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "windows",
    target_arch = "wasm32"
))]
pub use echolab_sim::DesktopSound;

#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "windows",
    target_arch = "wasm32"
))]
impl Sound for DesktopSound {
    fn start(signal: Signal) -> Result<Self, String> {
        Self::open(signal)
    }
    fn retune(&self, hz: u32) {
        self.set_frequency(hz);
    }
    fn playing(&self) -> Result<bool, String> {
        self.running()
    }
    fn stop(&self) {
        self.fade_out();
    }
}
