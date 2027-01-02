#![no_std]
#![forbid(unsafe_code)]

pub mod battery;
pub mod device_protocol;
pub mod metadata;
pub mod nano_layout;
pub mod peq;
pub mod playback_store;
pub mod player_image;
pub mod signal;
pub mod signal_store;
pub mod ui;

pub use ui::{UsbMode, UsbStatus};

pub const SAMPLE_RATE: u32 = 48_000;
static QUARTER: [i16; 257] = include!(concat!(env!("OUT_DIR"), "/sine.rs"));

/// Mono sine oscillator at -20 dBFS peak. Phase is measured in 1/48000 cycles.
pub struct Tone {
    phase: u32,
    hz: u32,
}

impl Tone {
    pub fn new(hz: u32) -> Option<Self> {
        (20..=20_000).contains(&hz).then_some(Self { phase: 0, hz })
    }

    /// Render consecutive blocks without resetting phase.
    pub fn render(&mut self, samples: &mut [i16]) {
        for sample in samples {
            *sample = self.next_sample();
        }
    }

    fn next_sample(&mut self) -> i16 {
        sine_point((self.advance() * 1024 + SAMPLE_RATE / 2) / SAMPLE_RATE)
    }

    fn advance(&mut self) -> u32 {
        let phase = self.phase;
        self.phase = (phase + self.hz) % SAMPLE_RATE;
        phase
    }
}

fn sine_point(index: u32) -> i16 {
    let x = (index % 256) as usize;
    match index / 256 {
        0 | 4 => QUARTER[x],
        1 => QUARTER[256 - x],
        2 => -QUARTER[x],
        _ => -QUARTER[256 - x],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_cycle() {
        let mut data = [0; 96];
        Tone::new(1000).unwrap().render(&mut data);
        assert_eq!(data[..48], data[48..]);
        assert_eq!([data[0], data[12], data[24], data[36]], [0, 3277, 0, -3277]);
    }
    #[test]
    fn blocks_preserve_phase() {
        let mut a = [0; 1024];
        let mut b = a;
        let mut tone = Tone::new(441).unwrap();
        for chunk in a.chunks_mut(37) {
            tone.render(chunk);
        }
        Tone::new(441).unwrap().render(&mut b);
        assert_eq!(a, b);
    }
    #[test]
    fn range() {
        for f in [0, 19, 20001, u32::MAX] {
            assert!(Tone::new(f).is_none());
        }
        for f in [20, 20000] {
            assert!(Tone::new(f).is_some());
        }
    }
}
