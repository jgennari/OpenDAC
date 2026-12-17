//! Desktop audio interfaces for the simulator.
mod music_audio;
pub use music_audio::{MusicAudio, PreparedMusic};
#[cfg(target_os = "macos")]
mod queue;
#[cfg(target_os = "macos")]
pub use queue::DesktopSound;
pub mod bench;
#[cfg(any(target_os = "macos", test))]
mod stream;
