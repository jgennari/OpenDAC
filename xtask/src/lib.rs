//! Offline build, validation, and packaging helpers for OpenDAC.

pub mod audio_baseline;
pub mod check_i2s_capture;
pub mod coverage;
pub mod csv;
pub mod elf;
pub mod json;
pub mod keep_firmware;
pub mod loader;
pub mod manifest;
pub mod measure_tone;
pub mod memory;
pub mod nano;
pub mod notices;
pub mod package_hardware;
pub mod package_player;
pub mod package_simulator;
pub mod player;
pub mod power_bench;
pub mod prepare_nano_flac;
pub mod recovery;
pub mod replay;
pub mod scope_wavs;
pub mod sha256;
pub mod stage_release;
pub mod util;
pub mod zip;
