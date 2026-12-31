//! Foreground-owned ring of validated, left-justified stereo PCM.
// Native PCM occupies bits 31–8. Keep all 24 bits of both channels.
pub(super) type PackedFrame = [u16; 3];

fn pack([left, right]: [i32; 2]) -> PackedFrame {
    [
        (left >> 16) as u16,
        (right >> 16) as u16,
        ((left >> 8) as u16 & 255) | (right as u16 & 0xff00),
    ]
}

fn unpack([left, right, low]: PackedFrame) -> [u32; 2] {
    [
        (u32::from(left) << 16) | (u32::from(low & 255) << 8),
        (u32::from(right) << 16) | u32::from(low & 0xff00),
    ]
}

pub(super) struct Ring<'a, const N: usize> {
    data: &'a mut [PackedFrame; N],
    #[cfg(not(target_arch = "arm"))]
    peaks: [u16; 2],
    head: usize,
    len: usize,
}

impl<'a, const N: usize> Ring<'a, N> {
    pub(super) fn new(data: &'a mut [PackedFrame; N]) -> Self {
        Self {
            data,
            #[cfg(not(target_arch = "arm"))]
            peaks: [0; 2],
            head: 0,
            len: 0,
        }
    }

    pub(super) fn free(&self) -> usize {
        N - self.len
    }

    /// The producer retains the entire chunk if there is insufficient space.
    pub(super) fn push(&mut self, pcm: &[[i32; 2]]) -> bool {
        if pcm.len() > self.free() {
            return false;
        }
        let mut tail = self.head + self.len;
        if tail >= N {
            tail -= N;
        }
        let first = pcm.len().min(N - tail);
        for (dst, &src) in self.data[tail..][..first].iter_mut().zip(pcm) {
            *dst = pack(src);
        }
        for (dst, &src) in self.data.iter_mut().zip(&pcm[first..]) {
            *dst = pack(src);
        }
        self.len += pcm.len();
        true
    }

    #[cfg(not(target_arch = "arm"))]
    pub(super) fn take_peaks(&mut self) -> [u16; 2] {
        core::mem::take(&mut self.peaks)
    }

    /// Pop a contiguous slice, limited to one bounded rendering step.
    pub(super) fn pop(&mut self, out: &mut [[u32; 2]]) -> usize {
        let head = self.head;
        let count = self.len.min(out.len()).min(N - head);
        self.len -= count;
        self.head += count;
        if self.head == N {
            self.head = 0;
        }
        #[cfg(not(target_arch = "arm"))]
        let [mut left, mut right] = self.peaks;
        for (dst, &frame) in out.iter_mut().zip(&self.data[head..][..count]) {
            #[cfg(not(target_arch = "arm"))]
            {
                left = left.max((frame[0] as i16).unsigned_abs());
                right = right.max((frame[1] as i16).unsigned_abs());
            }
            *dst = unpack(frame);
        }
        #[cfg(not(target_arch = "arm"))]
        {
            self.peaks = [left, right];
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_accumulate_across_partial_pops() {
        let mut data = [[0; 3]; 2];
        let mut ring = Ring::new(&mut data);
        assert!(ring.push(&[[i32::MIN, 0], [0, i32::MAX]]));
        for _ in 0..2 {
            assert_eq!(ring.pop(&mut [[0; 2]]), 1);
        }
        assert_eq!(ring.take_peaks(), [32768, 32767]);
    }

    #[test]
    fn peaks_are_per_channel_and_consume_only_popped_pcm() {
        let mut data = [[0; 3]; 3];
        let mut ring = Ring::new(&mut data);
        assert!(ring.push(&[[i32::MIN, 1 << 29], [0, i32::MAX]]));
        assert_eq!(ring.take_peaks(), [0; 2]);
        ring.pop(&mut [[0; 2]]);
        assert_eq!(ring.take_peaks(), [32768, 8192]);
        ring.pop(&mut [[0; 2]]);
        assert_eq!(ring.take_peaks(), [0, 32767]);
        assert_eq!(ring.take_peaks(), [0; 2]);
    }

    #[test]
    fn full_and_empty_preserve_stereo_order_across_wraps_and_backpressure() {
        fn frame(index: usize) -> [i32; 2] {
            let sample = (index as i32).wrapping_mul(0x1d69) << 8;
            [sample, !sample & !255]
        }
        const CAPACITY: usize = 8503;
        let mut data = [[0; 3]; CAPACITY];
        let mut ring = Ring::new(&mut data);
        let mut written = 0;
        let mut read = 0;
        let mut pcm = [[0; 2]; 128];
        let mut out = [[0; 2]; 128];
        assert_eq!(ring.pop(&mut out), 0);
        for step in 0..10_000 {
            let count = 1 + step % pcm.len();
            for (i, slot) in pcm[..count].iter_mut().enumerate() {
                *slot = frame(written + i);
            }
            if ring.push(&pcm[..count]) {
                written += count;
            }
            if step > 150 {
                let count = ring.pop(&mut out[..1 + step * 13 % 127]);
                for &got in &out[..count] {
                    assert_eq!(got, frame(read).map(|sample| sample as u32));
                    read += 1;
                }
            }
            assert_eq!(ring.free() + written - read, CAPACITY);
        }
        while read != written {
            let count = ring.pop(&mut out);
            for &got in &out[..count] {
                assert_eq!(got, frame(read).map(|sample| sample as u32));
                read += 1;
            }
        }
        assert_eq!(ring.free(), CAPACITY);
    }
}
