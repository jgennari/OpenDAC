#![no_std]
#![deny(unsafe_code)]

//! Shared drivers and playback models for the Echo Nano players.

pub mod adc;
pub mod audio;
pub mod audio_power;
pub mod clocks;
pub mod codec;
pub mod controls;
pub mod core_start;
pub mod decode_core;
pub mod display_power;
pub mod emmc;
pub mod fat;
#[cfg(any(feature = "player", not(target_arch = "arm")))]
pub mod flac;
pub mod i2s;
pub mod idle;
pub mod library;
#[cfg(feature = "player")]
pub mod mp3;
pub mod native_pipeline;
#[cfg(any(feature = "player", not(target_arch = "arm")))]
pub mod native_session;
pub mod oled;
pub mod panel_bus;
pub mod power;
pub mod preferences;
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
}

#[cfg(test)]
mod test_ui;

#[cfg(test)]
mod tests {
    use opendac::ui::{Framebuffer, Ui};

    /// Offline comparison fixture over one 1 kHz cycle and the rendered OLED.
    fn marker_for(frame: &Framebuffer) -> u32 {
        let mut samples = [0; 48];
        opendac::Tone::new(1000).unwrap().render(&mut samples);
        samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .chain((0..32).flat_map(|y| (0..128).map(move |x| u8::from(frame.pixel(x, y)))))
            .fold(0x811c_9dc5, |hash, byte| {
                (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
            })
    }

    #[test]
    fn marker_includes_home_pixels() {
        assert_eq!(opendac::SAMPLE_RATE, 48_000);
        let mut frame = Framebuffer::default();
        let blank = marker_for(&frame);
        // Fixed PCM fixture followed by 4096 dark pixels, independent of UI design.
        assert_eq!(blank, 0x50b4_676e);
        Ui::default().render(&mut frame);
        assert_ne!(marker_for(&frame), blank);
    }
}
