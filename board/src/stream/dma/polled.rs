//! Two-block PCM queue for a foreground loop that polls the transmitter.

use super::{BLOCK_FRAMES, Block};

/// Playback ran out of published frames before the source reached EOF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Underrun;

/// Alternates two caller-owned blocks between filling and reading.
pub struct Queue<'a> {
    blocks: &'a mut [Block; 2],
    // A nonzero length publishes a block until its last frame is read.
    published: [usize; 2],
    read_slot: usize,
    read_offset: usize,
    // Only the first unpublished slot in playback order can be filling.
    filling: usize,
    eof: bool,
}

impl<'a> Queue<'a> {
    pub fn new(blocks: &'a mut [Block; 2]) -> Self {
        Self {
            blocks,
            published: [0; 2],
            read_slot: 0,
            read_offset: 0,
            filling: 0,
            eof: false,
        }
    }

    /// Render up to `budget` frames and return the number rendered.
    ///
    /// A block becomes readable when full or when the source returns `None`.
    /// The first `None` ends the stream. A zero budget leaves the queue and
    /// source untouched.
    pub fn refill(&mut self, budget: usize, mut source: impl FnMut() -> Option<[i32; 2]>) -> usize {
        let mut rendered = 0;
        for slot in [self.read_slot, self.read_slot ^ 1] {
            if self.eof || rendered == budget {
                break;
            }
            if self.published[slot] != 0 {
                continue;
            }
            while self.filling < BLOCK_FRAMES && rendered < budget {
                let Some(frame) = source() else {
                    self.eof = true;
                    break;
                };
                self.blocks[slot][self.filling] = frame;
                self.filling += 1;
                rendered += 1;
            }
            if self.filling == BLOCK_FRAMES || self.eof {
                self.published[slot] = core::mem::take(&mut self.filling);
            }
        }
        rendered
    }

    /// Read the next published frame. After the final frame, return `Ok(None)`.
    /// On underrun, the caller must abort playback.
    pub fn pop(&mut self) -> Result<Option<[i32; 2]>, Underrun> {
        let end = self.published[self.read_slot];
        if end == 0 {
            return if self.eof { Ok(None) } else { Err(Underrun) };
        }

        let frame = self.blocks[self.read_slot][self.read_offset];
        self.read_offset += 1;
        if self.read_offset == end {
            self.published[self.read_slot] = 0;
            self.read_slot ^= 1;
            self.read_offset = 0;
        }
        Ok(Some(frame))
    }

    /// Total remaining readable frames across both blocks.
    pub fn ready(&self) -> usize {
        self.published[0] + self.published[1] - self.read_offset
    }

    /// Number of frames rendered into the block still being filled.
    pub fn pending(&self) -> usize {
        self.filling
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echolab::diagnostics::{Case, Plan, Route, Wave, render::Renderer};

    #[test]
    fn preserves_renderer_pcm_across_refill_and_playback_budgets() {
        let first = Case {
            wave: Wave::Pink,
            route: Route::Anti,
            ms: 25,
            ..Case::REFERENCE
        };
        let second = Case {
            wave: Wave::Sine,
            route: Route::Right,
            ..first
        };
        let plan = Plan::new(&[first, second], 1).unwrap();
        let mut renderer = Renderer::new(plan);
        let mut reference = Renderer::new(plan);
        let mut blocks = [[[i32::MIN; 2]; BLOCK_FRAMES]; 2];
        let mut queue = Queue::new(&mut blocks);
        assert_eq!(
            queue.refill(usize::MAX, || renderer.next_frame()),
            2 * BLOCK_FRAMES
        );

        for _ in 0..plan.frames() {
            assert_eq!(queue.pop(), Ok(reference.next_frame()));
            if queue.ready() <= BLOCK_FRAMES {
                assert!(queue.refill(13, || renderer.next_frame()) <= 13);
            }
        }
        assert_eq!(reference.next_frame(), None);
        assert_eq!(renderer.frames_sent(), plan.frames());
        assert_eq!((queue.ready(), queue.pending()), (0, 0));
        assert_eq!(queue.pop(), Ok(None));
    }

    #[test]
    fn eof_publishes_only_the_final_prefix_of_a_reused_block() {
        let mut blocks = [[[i32::MIN; 2]; BLOCK_FRAMES]; 2];
        let mut queue = Queue::new(&mut blocks);
        let mut frames = (0..2 * BLOCK_FRAMES as i32 + 1).map(|n| [n, -n]);
        assert_eq!(queue.refill(usize::MAX, || frames.next()), 2 * BLOCK_FRAMES);
        assert_eq!(queue.refill(1, || panic!("both blocks published")), 0);

        for n in 0..BLOCK_FRAMES as i32 {
            assert_eq!(queue.pop(), Ok(Some([n, -n])));
        }
        assert_eq!(queue.refill(1, || frames.next()), 1);
        assert_eq!((queue.ready(), queue.pending()), (BLOCK_FRAMES, 1));
        assert_eq!(queue.refill(0, || panic!("zero budget")), 0);
        assert_eq!(queue.refill(1, || frames.next()), 0);
        assert_eq!((queue.ready(), queue.pending()), (BLOCK_FRAMES + 1, 0));

        for n in BLOCK_FRAMES as i32..=2 * BLOCK_FRAMES as i32 {
            assert_eq!(queue.pop(), Ok(Some([n, -n])));
        }
        assert_eq!(queue.pop(), Ok(None));
        assert_eq!(queue.refill(1, || panic!("EOF is terminal")), 0);
        assert_eq!(queue.pop(), Ok(None));
    }

    #[test]
    fn reports_starvation_with_a_partial_refill() {
        let mut blocks = [[[i32::MIN; 2]; BLOCK_FRAMES]; 2];
        let mut queue = Queue::new(&mut blocks);
        assert_eq!(
            queue.refill(BLOCK_FRAMES + 1, || Some([1, 2])),
            BLOCK_FRAMES + 1
        );
        for _ in 0..BLOCK_FRAMES {
            assert_eq!(queue.pop(), Ok(Some([1, 2])));
        }
        assert_eq!((queue.ready(), queue.pending()), (0, 1));
        assert_eq!(queue.pop(), Err(Underrun));
        assert_eq!((queue.ready(), queue.pending()), (0, 1));
    }

    #[test]
    fn eof_on_a_block_boundary_publishes_no_extra_frames() {
        let mut blocks = [[[i32::MIN; 2]; BLOCK_FRAMES]; 2];
        let mut queue = Queue::new(&mut blocks);
        let mut frames = core::iter::repeat_n([1, 2], BLOCK_FRAMES);
        assert_eq!(queue.refill(BLOCK_FRAMES, || frames.next()), BLOCK_FRAMES);
        assert_eq!(queue.refill(1, || frames.next()), 0);
        assert_eq!((queue.ready(), queue.pending()), (BLOCK_FRAMES, 0));
        for _ in 0..BLOCK_FRAMES {
            assert_eq!(queue.pop(), Ok(Some([1, 2])));
        }
        assert_eq!(queue.pop(), Ok(None));

        let mut queue = Queue::new(&mut blocks);
        assert_eq!(queue.refill(1, || None), 0);
        assert_eq!(queue.pop(), Ok(None));
    }
}
