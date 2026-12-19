//! Audio interfaces for the simulator.
#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_arch = "wasm32"
))]
pub mod live_identity;
mod music_audio;
#[cfg(target_arch = "wasm32")]
pub use music_audio::media_progress;
pub use music_audio::{MusicAudio, PreparedMusic};

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod native_audio;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub use native_audio::DesktopSound;
#[cfg(target_os = "macos")]
mod queue;
#[cfg(target_os = "macos")]
pub use queue::DesktopSound;
#[cfg(target_arch = "wasm32")]
mod web_audio;
#[cfg(target_arch = "wasm32")]
pub use web_audio::DesktopSound;
#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "windows",
    target_arch = "wasm32",
    test
))]
mod stream;

pub mod nano;
