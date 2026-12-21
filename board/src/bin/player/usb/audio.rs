use echolab_board::stream::music::Gain;

pub(super) const PACKET: usize = 196;
const CAPACITY: usize = 256;
const PREFILL: usize = 144;

/// The I²S and USB clocks run independently. Interpolate one frame of
/// correction per 256 output frames outside the queue's target band.
pub struct Audio {
    frames: [[i16; 2]; CAPACITY],
    head: usize,
    len: usize,
    phase: u8,
    packets: u32,
    playing: bool,
    gain: Gain,
    last: [i16; 2],
    fade: u8,
}

impl Audio {
    pub fn new(volume: u8) -> Self {
        Self {
            frames: [[0; 2]; CAPACITY],
            head: 0,
            len: 0,
            phase: 0,
            packets: 0,
            playing: false,
            gain: Gain::new(volume),
            last: [0; 2],
            fade: 0,
        }
    }

    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
        self.phase = 0;
        self.playing = false;
        self.gain.restart();
        self.last = [0; 2];
        self.fade = 0;
    }

    pub(super) fn receive(&mut self, bytes: &[u8]) {
        if bytes.is_empty() || bytes.len() > PACKET || !bytes.len().is_multiple_of(4) {
            return;
        }
        if self.len + bytes.len() / 4 > CAPACITY {
            self.clear();
        }
        self.packets = self.packets.wrapping_add(1);
        for &[l0, l1, r0, r1] in bytes.as_chunks::<4>().0 {
            let index = (self.head + self.len) % CAPACITY;
            self.frames[index] = [i16::from_le_bytes([l0, l1]), i16::from_le_bytes([r0, r1])];
            self.len += 1;
        }
    }

    pub fn packets(&self) -> u32 {
        self.packets
    }

    pub fn prefilled(&self) -> bool {
        self.len >= PREFILL
    }

    fn pop(&mut self) -> [i16; 2] {
        let frame = self.frames[self.head];
        self.head = (self.head + 1) % CAPACITY;
        self.len -= 1;
        frame
    }

    pub fn sample(&mut self) -> [i16; 2] {
        if self.fade != 0 {
            self.fade -= 1;
            return self
                .last
                .map(|sample| (i32::from(sample) * i32::from(self.fade) / 32) as i16);
        }
        if !self.playing {
            if !self.prefilled() {
                return [0; 2];
            }
            self.playing = true;
        }
        if self.len == 0 {
            self.playing = false;
            self.gain.restart();
            self.fade = 31;
            return self.last.map(|sample| (i32::from(sample) * 31 / 32) as i16);
        }
        self.phase = self.phase.wrapping_add(1);
        let frame = if self.phase != 0 {
            self.pop()
        } else if self.len > 192 {
            let a = self.pop();
            let b = self.pop();
            average(a, b)
        } else if (2..96).contains(&self.len) {
            average(
                self.frames[self.head],
                self.frames[(self.head + 1) % CAPACITY],
            )
        } else {
            self.pop()
        };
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
    }
}
