//! The only native interface is the macOS output queue. No shared or board
//! code depends on this crate.
#[cfg(target_os = "macos")]
mod queue;
#[cfg(target_os = "macos")]
pub use queue::DesktopSound;
#[cfg(any(target_os = "macos", test))]
mod stream;
