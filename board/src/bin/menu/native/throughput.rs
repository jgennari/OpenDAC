//! Session-local measurements for the NTM1 report.
#[derive(Default)]
pub(super) struct Throughput {
    words: [u32; 14],
    origin: u32,
    input_last: u32,
    play_last: u32,
    wait_since: u32,
    wait_accounted: u32,
    empty_since: u32,
}

impl Throughput {
    pub(super) const fn new() -> Self {
        Self {
            words: [0; 14],
            origin: 0,
            input_last: 0,
            play_last: 0,
            wait_since: 0,
            wait_accounted: 0,
            empty_since: 0,
        }
    }

    pub(super) fn report(&self) -> [u32; 14] {
        self.words
    }

    pub(super) fn begin(&mut self, now: u32) {
        self.origin = now;
    }

    pub(super) fn input_tick(&mut self, now: u32) -> u32 {
        self.words[0] = now.wrapping_sub(self.origin);
        let stamp = now | 1;
        if self.input_last != 0 {
            self.words[7] = self.words[7].max(stamp.wrapping_sub(self.input_last));
        }
        self.input_last = stamp;
        stamp
    }

    pub(super) fn file_read(&mut self, bytes: usize) {
        self.words[1] += bytes as u32;
        self.words[10] += u32::from(bytes == 0);
    }

    pub(super) fn delivered(&mut self, bytes: usize) {
        self.words[2] += bytes as u32;
    }

    pub(super) fn input_wait(&mut self, stamp: u32, bytes: usize) {
        if self.wait_since != 0 {
            self.words[8] = self.words[8].saturating_add(stamp.wrapping_sub(self.wait_accounted));
            self.words[9] = self.words[9].max(stamp.wrapping_sub(self.wait_since));
        } else if bytes == 0 {
            self.wait_since = stamp;
        }
        self.wait_accounted = stamp;
        if bytes != 0 {
            self.wait_since = 0;
        }
    }

    pub(super) fn play_tick(&mut self, now: u32) -> bool {
        self.words[0] = now.wrapping_sub(self.origin);
        let stamp = now | 1;
        if self.play_last != 0 {
            let gap = stamp.wrapping_sub(self.play_last);
            if gap > self.words[12] {
                self.words[12] = gap;
                self.words[13] = self.words[0];
            }
        }
        let sample_cal = (stamp ^ self.play_last) >= 1024;
        self.play_last = stamp;
        sample_cal
    }

    pub(super) fn pcm(&mut self, frames: usize) {
        self.words[3] = self.words[3].saturating_add(frames as u32);
    }

    pub(super) fn pcm_wait(&mut self, ready: bool, measure: bool) {
        let stamp = self.play_last;
        if measure && self.empty_since != 0 {
            self.words[11] = self.words[11].max(stamp.wrapping_sub(self.empty_since));
        } else if measure && !ready {
            self.empty_since = stamp;
        }
        if ready || !measure {
            self.empty_since = 0;
        }
    }

    pub(super) fn cal(&mut self, timing: Option<[u32; 3]>) {
        if let Some(timing) = timing {
            self.words[4..7].copy_from_slice(&timing);
        }
    }
}
