use opendac_board::stream::music::Gain;

pub(super) const PACKET: usize = 196;
const CAPACITY: usize = 256;
const PREFILL: usize = 144;

// DAC1 payload word offsets.
pub const STARTS: usize = 0;
const PACKETS: usize = 1;
const INPUT_FRAMES: usize = 2;
const INVALID_PACKETS: usize = 3;
const OVERFLOWS: usize = 4;
const QUEUE_MIN: usize = 5;
const QUEUE_MAX: usize = 6;
const INSERTIONS: usize = 7;
const REMOVALS: usize = 8;
const UNDERRUNS: usize = 9;
const OUTPUT_FRAMES: usize = 10;
const PREFILL_SILENCE: usize = 11;
pub const STOP: usize = 12;
pub const ERROR: usize = 13;
pub type Profile = [u32; 14];

/// The I²S and USB clocks run independently. Interpolate one frame of
/// correction per 256 output frames outside the queue's target band.
pub struct Audio {
    frames: [[i16; 2]; CAPACITY],
    head: usize,
    len: usize,
    phase: u8,
    pub profile: Profile,
    playing: bool,
    gain: Gain,
    last: [i16; 2],
    peaks: [u16; 2],
    fade: u8,
}

impl Audio {
    pub fn new(volume: u8) -> Self {
        Self {
            frames: [[0; 2]; CAPACITY],
            head: 0,
            len: 0,
            phase: 0,
            profile: {
                let mut profile = [0; 14];
                profile[QUEUE_MIN] = CAPACITY as u32;
                profile
            },
            playing: false,
            gain: Gain::new(volume),
            last: [0; 2],
            peaks: [0; 2],
            fade: 0,
        }
    }

    #[inline(never)]
    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
        self.phase = 0;
        self.playing = false;
        self.gain.restart();
        self.last = [0; 2];
        self.peaks = [0; 2];
        self.fade = 0;
    }

    #[inline(never)]
    pub(super) fn receive(&mut self, bytes: &[u8]) {
        if bytes.is_empty() || bytes.len() > PACKET || !bytes.len().is_multiple_of(4) {
            self.count(INVALID_PACKETS, 1);
            return;
        }
        if self.len + bytes.len() / 4 > CAPACITY {
            self.count(OVERFLOWS, 1);
            self.clear();
        }
        self.count(PACKETS, 1);
        self.count(INPUT_FRAMES, (bytes.len() / 4) as u32);
        for &[l0, l1, r0, r1] in bytes.as_chunks::<4>().0 {
            let index = (self.head + self.len) % CAPACITY;
            self.frames[index] = [i16::from_le_bytes([l0, l1]), i16::from_le_bytes([r0, r1])];
            self.len += 1;
        }
        self.profile[QUEUE_MAX] = self.profile[QUEUE_MAX].max(self.len as u32);
    }

    fn count(&mut self, field: usize, amount: u32) {
        self.profile[field] = self.profile[field].wrapping_add(amount);
    }

    pub fn finish(&mut self, profile: &mut Profile) {
        // A frame decision leaves at most CAPACITY - 1 queued frames.
        // Export the untouched minimum as zero.
        if self.profile[QUEUE_MIN] == CAPACITY as u32 {
            self.profile[QUEUE_MIN] = 0;
        }
        *profile = self.profile;
    }

    pub fn packets(&self) -> u32 {
        self.profile[PACKETS]
    }

    pub fn prefilled(&self) -> bool {
        self.len >= PREFILL
    }

    pub fn set_volume(&mut self, volume: u8) {
        self.gain.set(volume);
    }

    pub fn take_peaks(&mut self) -> [u16; 2] {
        core::mem::take(&mut self.peaks)
    }

    fn pop(&mut self) -> [i16; 2] {
        let frame = self.frames[self.head];
        self.head = (self.head + 1) % CAPACITY;
        self.len -= 1;
        self.peaks[0] = self.peaks[0].max(frame[0].unsigned_abs());
        self.peaks[1] = self.peaks[1].max(frame[1].unsigned_abs());
        frame
    }

    #[inline(never)]
    pub fn sample(&mut self) -> [i16; 2] {
        self.count(OUTPUT_FRAMES, 1);
        if self.fade != 0 {
            self.fade -= 1;
            return self
                .last
                .map(|sample| (i32::from(sample) * i32::from(self.fade) / 32) as i16);
        }
        if !self.playing {
            if !self.prefilled() {
                self.count(PREFILL_SILENCE, 1);
                return [0; 2];
            }
            self.playing = true;
        }
        if self.len == 0 {
            self.count(UNDERRUNS, 1);
            self.playing = false;
            self.gain.restart();
            self.fade = 31;
            return self.last.map(|sample| (i32::from(sample) * 31 / 32) as i16);
        }
        self.phase = self.phase.wrapping_add(1);
        let frame = if self.phase != 0 {
            self.pop()
        } else if self.len > 192 {
            self.count(REMOVALS, 1);
            let a = self.pop();
            let b = self.pop();
            average(a, b)
        } else if (2..96).contains(&self.len) {
            self.count(INSERTIONS, 1);
            average(
                self.frames[self.head],
                self.frames[(self.head + 1) % CAPACITY],
            )
        } else {
            self.pop()
        };
        self.profile[QUEUE_MIN] = self.profile[QUEUE_MIN].min(self.len as u32);
        self.last = self.gain.apply(frame);
        self.last
    }
}

fn average(a: [i16; 2], b: [i16; 2]) -> [i16; 2] {
    core::array::from_fn(|index| ((i32::from(a[index]) + i32::from(b[index])) / 2) as i16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefill_underflow_and_restart() {
        let mut audio = Audio::new(15);
        for _ in 0..2 {
            audio.receive(&[0x55; 192]);
        }
        assert_eq!(audio.sample(), [0; 2]);
        audio.receive(&[0x55; 192]);
        assert!(audio.prefilled());
        for _ in 0..144 {
            audio.sample();
        }
        for _ in 0..32 {
            audio.sample();
        }
        assert_eq!(audio.sample(), [0; 2]);
        assert!(!audio.prefilled());
    }

    #[test]
    fn profile_covers_prefill_overflow_underrun_and_clear() {
        let mut audio = Audio::new(15);
        let mut profile = [0; 14];
        audio.finish(&mut profile);
        assert_eq!(profile, [0; 14]);

        let mut audio = Audio::new(15);
        audio.receive(&[]);
        audio.receive(&[0; 5]);
        audio.receive(&[0; PACKET + 4]);
        assert_eq!(audio.sample(), [0; 2]);

        for _ in 0..6 {
            audio.receive(&[0; 192]);
        }
        // Packet six discards the previous 240 frames and starts a new queue.
        assert_eq!(audio.len, 48);
        for _ in 0..2 {
            audio.receive(&[0; 192]);
        }
        for _ in 0..145 {
            audio.sample();
        }
        audio.clear();
        audio.finish(&mut profile);
        assert_eq!(profile, [0, 8, 384, 3, 1, 0, 240, 0, 0, 1, 146, 1, 0, 0]);
    }

    #[test]
    fn volume_changes_ramp_and_peaks_stay_pre_gain() {
        let mut audio = Audio::new(25);
        let mut packet = [0; 192];
        for frame in packet.chunks_exact_mut(4) {
            frame.copy_from_slice(&[0, 0x80, 0, 0x20]);
        }
        for _ in 0..3 {
            audio.receive(&packet);
        }
        let mut samples = 0;
        let mut next = |audio: &mut Audio| {
            if samples % 48 == 0 {
                audio.receive(&packet);
            }
            samples += 1;
            audio.sample()
        };
        for _ in 0..480 {
            next(&mut audio);
        }
        assert_eq!(next(&mut audio), [-8192, 2048]);
        assert_eq!(audio.take_peaks(), [32768, 8192]);
        audio.set_volume(100);
        for n in 1..=480 {
            audio.set_volume(100);
            let gain = 8192 + 24576 * n / 480;
            assert_eq!(next(&mut audio), [(-gain) as i16, (gain / 4) as i16]);
        }
        assert_eq!(audio.take_peaks(), [32768, 8192]);
        assert_eq!(audio.take_peaks(), [0; 2]);
        next(&mut audio);
        audio.clear();
        assert_eq!(audio.take_peaks(), [0; 2]);
        assert_eq!(audio.sample(), [0; 2]);
    }

    #[test]
    fn drift_adjustments_are_stereo_and_bounded() {
        let mut audio = Audio::new(15);
        assert_eq!(
            average([i16::MAX, i16::MIN], [i16::MAX, i16::MIN]),
            [i16::MAX, i16::MIN]
        );
        for _ in 0..5 {
            audio.receive(&[0; 192]);
        }
        audio.phase = 255;
        audio.sample();
        assert_eq!(audio.len, 238);
        audio.len = 50;
        audio.phase = 255;
        audio.sample();
        assert_eq!(audio.len, 50);
        audio.receive(&[1; 5]);
        assert_eq!(audio.len, 50);
        assert_eq!(audio.profile[INSERTIONS], 1);
        assert_eq!(audio.profile[REMOVALS], 1);
        assert_eq!(audio.profile[QUEUE_MIN], 50);
    }
}
