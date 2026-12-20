#![no_std]
#![deny(unsafe_code)]

//! Pure models for the Echo Nano offline startup experiment.

pub mod adc;
pub mod audio;
pub mod audio_power;
pub mod clocks;
pub mod codec;
pub mod controls;
pub mod core_start;
pub mod decode_core;
pub mod display_power;
pub mod fat;
#[cfg(any(feature = "live-flac", not(target_arch = "arm")))]
pub mod flac;
pub mod i2s;
pub mod idle;
pub mod library;
#[cfg(feature = "live-player")]
pub mod mp3;
pub mod native_pipeline;
#[cfg(any(feature = "live-flac", not(target_arch = "arm")))]
pub mod native_session;
pub mod oled;
pub mod panel_bus;
pub mod power;
pub mod rails;
pub mod registers;
pub mod sd;
pub mod stream;
pub mod wav;

/// Half-open byte ranges from the [RKNanoD TRM, table 12-1](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=261).
/// The chip map does not imply that the loader makes any bank available.
pub mod memory {
    use core::ops::Range;

    pub const SYSRAM0: Range<u32> = 0x0300_0000..0x0305_0000;
    pub const SYSRAM1: Range<u32> = 0x0305_0000..0x0309_0000;
    pub const HIGHRAM0: Range<u32> = 0x0100_0000..0x0102_0000;
    pub const HIGHRAM1: Range<u32> = 0x0102_0000..0x0106_0000;
    pub const PMUSRAM: Range<u32> = 0x0309_0000..0x030a_0000;

    /// Hypothetical emulator allocations, mirrored in offline.ld.
    pub const MARKER: Range<u32> = 0x0300_0000..0x0300_0004;
    pub const STACK: Range<u32> = 0x0300_3000..0x0300_4000;
    pub const IMAGE: Range<u32> = 0x0305_0000..0x0305_4000;
}

use echolab::ui::{Framebuffer, Ui};

/// FNV-1a over one 1 kHz cycle of little-endian i16 PCM at 48 kHz,
/// followed by the home screen in row-major order (one byte per pixel).
pub fn startup_marker() -> u32 {
    let mut frame = Framebuffer::default();
    Ui::default().render(&mut frame);
    marker_for(&frame)
}

fn marker_for(frame: &Framebuffer) -> u32 {
    let mut samples = [0; 48];
    echolab::Tone::new(1000).unwrap().render(&mut samples);
    samples
        .iter()
        .flat_map(|s| s.to_le_bytes())
        .chain((0..32).flat_map(|y| (0..128).map(move |x| u8::from(frame.pixel(x, y)))))
        .fold(0x811c_9dc5, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        })
}

#[cfg(test)]
mod test_ui;

#[cfg(test)]
mod tests {
    use super::memory::*;

    #[test]
    fn windows_fit_distinct_banks_without_overlap() {
        assert_eq!(MARKER.len(), 4);
        assert_eq!(MARKER.start % 4, 0);
        assert!(SYSRAM0.contains(&MARKER.start));
        assert!(!STACK.contains(&(MARKER.end - 1)));
        assert_eq!(STACK.len(), 4096);
        assert_eq!(STACK.end % 8, 0);
        assert!(SYSRAM0.contains(&(STACK.end - 1)));
        assert_eq!(IMAGE.start, SYSRAM1.start);
        assert_eq!(IMAGE.len(), 16384);
        assert!(SYSRAM1.contains(&(IMAGE.end - 1)));
    }

    #[test]
    fn marker_includes_home_pixels() {
        assert_eq!(echolab::SAMPLE_RATE, 48_000);
        let blank = super::marker_for(&super::Framebuffer::default());
        // Fixed PCM fixture followed by 4096 dark pixels, independent of UI design.
        assert_eq!(blank, 0x50b4_676e);
        assert_ne!(super::startup_marker(), blank);
    }
}
