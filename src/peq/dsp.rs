//! Ten-band stereo PEQ for left-justified PCM.
//!
//! Prepare a profile away from the audio deadline. Apply it with
//! [`Engine::configure`] between blocks. The caller owns revision and output
//! level approval, and resets the engine at track or output-rate boundaries.

mod design;
pub use design::{Headroom, Preparation, PrepareError, Prepared, band_response_db};

#[cfg(test)]
mod tests;

const COEFF_BITS: u32 = 30;
const TRIM_BITS: u32 = 29;
const UNITY: i32 = 1 << TRIM_BITS;
#[cfg(not(peq_thumbv7m))]
const STAGE_LIMIT: i32 = (1 << 29) - 1;
const FADE_FRAMES: u16 = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Coefficients {
    b: [i32; 3],
    feedback: [i32; 2],
    bits: u32,
}

impl Coefficients {
    const IDENTITY: Self = Self {
        b: [1 << COEFF_BITS, 0, 0],
        feedback: [0; 2],
        bits: COEFF_BITS,
    };
}

#[derive(Clone, Copy)]
struct Delay([i64; 2]);

impl Delay {
    const ZERO: Self = Self([0; 2]);

    #[cfg(peq_thumbv7m)]
    fn block<const CHANNEL: usize>(&mut self, coeff: &Coefficients, pcm: &mut [[i32; 2]]) -> u32 {
        let [b0, b1, b2] = coeff.b;
        let [f1, f2] = coeff.feedback;
        opendac_peq_kernel::block(
            &mut self.0,
            &[b0, b1, b2, f1, f2],
            coeff.bits,
            pcm,
            CHANNEL == 1,
        )
    }

    #[cfg(not(peq_thumbv7m))]
    #[inline(always)]
    fn block<const CHANNEL: usize>(&mut self, coeff: &Coefficients, pcm: &mut [[i32; 2]]) -> u32 {
        let mut hits = 0;
        let [mut first, mut second] = self.0;
        let [b0, b1, b2] = coeff.b;
        let [f1, f2] = coeff.feedback;
        let bits = coeff.bits;
        let rounding = 1 << (bits - 1);
        for frame in pcm {
            let input = i64::from(frame[CHANNEL]);
            // The 29 magnitude bits in each sample leave room for all
            // five signed long products and the rounding remainder.
            let accum = i64::from(b0) * input + first;
            let rounded = (accum + rounding) >> bits;
            let bounded = rounded.clamp(-i64::from(STAGE_LIMIT), i64::from(STAGE_LIMIT));
            let fraction = if rounded == bounded {
                // Low-word subtraction reconstructs the discarded fraction.
                i64::from((accum as i32).wrapping_sub((bounded as i32) << bits))
            } else {
                hits += 1;
                0
            };
            frame[CHANNEL] = bounded as i32;
            let output = i64::from(bounded as i32);
            first = i64::from(b1) * input + i64::from(f1) * output + second + fraction;
            second = i64::from(b2) * input + i64::from(f2) * output;
        }
        self.0 = [first, second];
        hits
    }
}

/// Measured saturation counts since the last read. Each channel counts separately.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Clips {
    /// Samples exceeding the signed PCM output range, including during a ramp.
    pub output: u32,
    /// Filter-stage samples exceeding an internal rail.
    pub internal: u32,
}

/// Foreground-owned filter state. Construct with [`Self::new`] for exact bypass.
pub struct Engine {
    active: Prepared,
    target: Prepared,
    delay: [[Delay; 2]; 10],
    envelope: u16,
    trim: i32,
    trim_step: i32,
    trim_remaining: u16,
    clips: Clips,
}

impl Engine {
    pub const fn new() -> Self {
        Self {
            active: Prepared::BYPASS,
            target: Prepared::BYPASS,
            delay: [[Delay::ZERO; 2]; 10],
            envelope: FADE_FRAMES,
            trim: UNITY,
            trim_step: 0,
            trim_remaining: 0,
            clips: Clips {
                output: 0,
                internal: 0,
            },
        }
    }

    /// Install the latest target at a block boundary. Coefficient changes fade
    /// down before switching banks. Gain-only changes retain the delay history.
    pub fn configure(&mut self, prepared: &Prepared) {
        if self.target == *prepared {
            return;
        }
        self.target = *prepared;
        if self.same_filters() {
            self.ramp_trim(prepared.trim);
        } else {
            self.trim_remaining = 0;
        }
    }

    /// Apply the safety ceiling to the outgoing bank during a filter change.
    pub fn configure_with_ceiling(&mut self, prepared: &Prepared, safety: &Prepared) {
        self.configure(prepared);
        if !self.same_filters() {
            self.trim = self.trim.min(safety.trim);
        }
    }

    /// Drop previous histories and telemetry at a track or rate boundary.
    /// The next input starts from silence when the configuration is active.
    pub fn reset(&mut self, prepared: &Prepared) {
        self.active = *prepared;
        self.target = *prepared;
        self.delay = [[Delay::ZERO; 2]; 10];
        self.envelope = if prepared.count != 0 || prepared.trim != UNITY {
            0
        } else {
            FADE_FRAMES
        };
        self.trim = prepared.trim;
        self.trim_step = 0;
        self.trim_remaining = 0;
        self.clips = Clips::default();
    }

    /// True once the latest target is installed and all ramps have settled.
    pub fn settled(&self) -> bool {
        self.same_filters() && self.envelope == FADE_FRAMES && self.trim_remaining == 0
    }

    /// Read and clear saturation telemetry.
    pub fn take_clips(&mut self) -> Clips {
        core::mem::take(&mut self.clips)
    }

    /// Process a block of stereo frames in place. Neutral bypass is bit-identical.
    pub fn process(&mut self, mut pcm: &mut [[i32; 2]]) {
        let changing = !self.same_filters();
        if self.active.count == 0
            && self.trim == UNITY
            && !changing
            && self.envelope == FADE_FRAMES
            && self.trim_remaining == 0
        {
            return;
        }
        if changing {
            // Keep a single filter bank live. Process only the old bank's
            // nonzero fade-out frames before reaching the switch point.
            let len = pcm.len().min(usize::from(self.envelope.saturating_sub(1)));
            let (old, remaining) = pcm.split_at_mut(len);
            self.render(old, true);
            if remaining.is_empty() {
                return;
            }
            let (switch, rest) = remaining.split_at_mut(1);
            switch[0] = [0; 2];
            self.active = self.target;
            self.delay = [[Delay::ZERO; 2]; 10];
            self.envelope = 0;
            self.trim = self.target.trim;
            self.trim_remaining = 0;
            pcm = rest;
        }
        self.render(pcm, false);
    }

    fn render(&mut self, pcm: &mut [[i32; 2]], fading_out: bool) {
        let shift = self.active.shift;
        let count = usize::from(self.active.count);
        if count != 0 {
            for [left, right] in &mut *pcm {
                *left >>= shift;
                *right >>= shift;
            }
            for (coeff, [left, right]) in self.active.coeff[..count].iter().zip(&mut self.delay) {
                let hits = left
                    .block::<0>(coeff, pcm)
                    .saturating_add(right.block::<1>(coeff, pcm));
                self.clips.internal = self.clips.internal.saturating_add(hits);
            }
        }

        if !fading_out && self.envelope == FADE_FRAMES && self.trim_remaining == 0 {
            self.render_steady(pcm, shift);
            return;
        }

        let output_shift = TRIM_BITS - u32::from(shift);
        let rounding = (1u32 << output_shift) >> 1;
        for [left, right] in pcm {
            if fading_out {
                self.envelope -= 1;
            } else if self.envelope < FADE_FRAMES {
                self.envelope += 1;
            }
            if self.trim_remaining != 0 {
                self.trim_remaining -= 1;
                self.trim += self.trim_step;
                if self.trim_remaining == 0 {
                    self.trim = self.target.trim;
                }
            }
            let gain = if self.envelope == FADE_FRAMES {
                self.trim
            } else {
                ((i64::from(self.trim) * i64::from(self.envelope)) >> 8) as i32
            };
            *left = self.output(*left, output_shift, rounding, gain);
            *right = self.output(*right, output_shift, rounding, gain);
        }
    }

    fn render_steady(&mut self, pcm: &mut [[i32; 2]], shift: u8) {
        if self.trim == UNITY {
            // Unity trim cancels the Q29 division exactly. A shift that
            // loses a non-sign bit is equivalent to output saturation.
            for sample in pcm.as_flattened_mut() {
                let restored = *sample << shift;
                *sample = if restored >> shift == *sample {
                    restored
                } else {
                    self.clip_output(*sample >> 31)
                };
            }
        } else {
            let output_shift = TRIM_BITS - u32::from(shift);
            let rounding = (1u32 << output_shift) >> 1;
            for sample in pcm.as_flattened_mut() {
                *sample = self.output(*sample, output_shift, rounding, self.trim);
            }
        }
    }

    fn same_filters(&self) -> bool {
        self.active.count == self.target.count
            && self.active.shift == self.target.shift
            && self.active.coeff == self.target.coeff
    }

    fn ramp_trim(&mut self, target: i32) {
        let delta = target - self.trim;
        self.trim_step = delta / i32::from(FADE_FRAMES);
        self.trim_remaining = if delta == 0 { 0 } else { FADE_FRAMES };
    }

    #[inline(always)]
    fn output(&mut self, sample: i32, shift: u32, rounding: u32, gain: i32) -> i32 {
        let restored = (i64::from(sample) * i64::from(gain) + i64::from(rounding)) >> shift;
        let pcm = restored as i32;
        if restored == i64::from(pcm) {
            pcm
        } else {
            self.clip_output((restored >> 63) as i32)
        }
    }

    #[inline(always)]
    fn clip_output(&mut self, sign: i32) -> i32 {
        self.clips.output = self.clips.output.saturating_add(1);
        i32::MAX ^ sign
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}
