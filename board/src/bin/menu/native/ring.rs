//! Foreground-owned ring of validated, left-justified stereo PCM.
type Frame = [i32; 2];

pub(super) struct Ring<'a, const N: usize> {
    data: &'a mut [Frame; N],
    head: usize,
    len: usize,
}

impl<'a, const N: usize> Ring<'a, N> {
    pub(super) fn new(data: &'a mut [Frame; N]) -> Self {
        Self {
            data,
            head: 0,
            len: 0,
        }
    }

    pub(super) fn free(&self) -> usize {
        N - self.len
    }

    /// The producer retains the entire chunk if there is insufficient space.
    pub(super) fn push(&mut self, pcm: &[Frame]) -> bool {
        if pcm.len() > self.free() {
            return false;
        }
        let mut tail = self.head + self.len;
        if tail >= N {
            tail -= N;
        }
        let first = pcm.len().min(N - tail);
        self.data[tail..][..first].copy_from_slice(&pcm[..first]);
        self.data[..pcm.len() - first].copy_from_slice(&pcm[first..]);
        self.len += pcm.len();
        true
    }

    /// Pop a contiguous slice, limited to one bounded rendering step.
    pub(super) fn pop(&mut self, limit: usize) -> &[Frame] {
        let head = self.head;
        let count = self.len.min(limit).min(N - head);
        self.len -= count;
        self.head += count;
        if self.head == N {
            self.head = 0;
        }
        &self.data[head..][..count]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_reject_retry_and_partial_final_read() {
        let mut data = [[0; 2]; 5];
        let mut ring = Ring::new(&mut data);
        let pcm = [[1, -1], [2, -2], [3, -3], [4, -4], [5, -5], [6, -6]];
        assert!(ring.pop(8).is_empty());
        assert!(ring.push(&pcm[..4]));
        assert!(!ring.push(&pcm[4..]));
        assert_eq!(ring.pop(1), &pcm[..1]);
        assert!(ring.push(&pcm[4..]));
        assert_eq!(ring.free(), 0);
        assert!(!ring.push(&pcm[..1]));
        assert!(ring.pop(0).is_empty());
        assert_eq!(ring.pop(8), &pcm[1..5]);
        assert_eq!(ring.pop(8), &pcm[5..]);
        assert!(ring.pop(8).is_empty());
        assert_eq!(ring.free(), 5);
    }

    #[test]
    fn full_and_empty_preserve_stereo_order_across_all_wrap_positions() {
        let mut data = [[0; 2]; 7390];
        let mut ring = Ring::new(&mut data);
        let mut written = 0_i32;
        let mut read = 0_i32;
        let mut pcm = [[0; 2]; 128];
        for step in 0..10_000 {
            let count = 1 + step % pcm.len();
            for (i, frame) in pcm[..count].iter_mut().enumerate() {
                let sample = (written + i as i32) << 8;
                *frame = [sample, !sample & !255];
            }
            if ring.push(&pcm[..count]) {
                written += count as i32;
            }
            if step > 120 {
                for &frame in ring.pop(1 + step * 13 % 127) {
                    let sample = read << 8;
                    assert_eq!(frame, [sample, !sample & !255]);
                    read += 1;
                }
            }
            assert_eq!(ring.free() + (written - read) as usize, 7390);
        }
        while read != written {
            for &frame in ring.pop(128) {
                let sample = read << 8;
                assert_eq!(frame, [sample, !sample & !255]);
                read += 1;
            }
        }
        assert_eq!(ring.free(), 7390);
    }
}
