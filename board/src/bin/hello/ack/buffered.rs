//! Bounded muted qualification. The producer runs ahead of the FIFO. Stop gain
//! belongs to the sink so even a full queue starts fading on the next pair.
#[cfg(feature = "live-edit64")]
use echolab::diagnostics::{edit_wire::Snapshot, transition::Source as Pcm};
#[cfg(feature = "live-matrix64")]
use echolab::diagnostics::{matrix, render::Renderer as Pcm};
use echolab::live::Report;
#[cfg(not(any(feature = "live-matrix64", feature = "live-edit64")))]
use echolab::{SAMPLE_RATE, signal::Signal};
#[cfg(not(any(feature = "live-matrix64", feature = "live-edit64")))]
use echolab_board::stream::Pcm;
use echolab_board::stream::{
    FADE_FRAMES,
    dma::{Block, polled::Queue},
};
#[cfg(not(any(feature = "live-matrix64", feature = "live-edit64")))]
const LIMIT: u32 = 3 * SAMPLE_RATE;

fn tick() -> u32 {
    // SAFETY: menu has started the core-clock SysTick with a 24-bit reload.
    unsafe { (0xe000_e018 as *const u32).read_volatile() }
}
fn elapsed(start: u32, now: u32) -> u32 {
    start.wrapping_sub(now) & 0xff_ffff
}

#[derive(Default)]
pub struct Stats {
    pub frames: u32,
    blocks: u32,
    slice: u32,
    refill: u32,
    min_words: u32,
    pub fifo_errors: u32,
    missed: u32,
    stop: u32,
    pub stack: u32,
    polls: u32,
    pub inputs: u32,
    pub oled: u32,
    gap: u32,
    #[cfg(any(feature = "live-matrix64", feature = "live-edit64"))]
    pub hash: u32,
    #[cfg(feature = "live-edit64")]
    pub edit: Snapshot,
}

impl Stats {
    #[cfg(feature = "live-matrix64")]
    pub fn matrix_reply(&mut self, req: &Report, id: &mut u8, idle: bool) -> Option<Report> {
        if req[..2] != [1, 14] || req[4] > 2 || req[5..].iter().any(|&b| b != 0) {
            return None;
        }
        if idle && req[4] != 0 && req[4] != *id {
            *id = req[4];
            *self = Self::default();
        }
        let mut out = *req;
        out[1] = 0x8e;
        out[4..8].copy_from_slice(b"MAT1");
        out[8..12].copy_from_slice(&u32::from(*id).to_le_bytes());
        out[12..16].copy_from_slice(&matrix::plan(*id)?.frames().to_le_bytes());
        out[16..20].copy_from_slice(&self.hash.to_le_bytes());
        Some(out)
    }

    pub fn reply(&self, req: &Report) -> Option<Report> {
        if req[..2] != [1, 13] || req[4..].iter().any(|&b| b != 0) {
            return None;
        }
        let mut out = *req;
        out[1] = 0x8d;
        out[4..8].copy_from_slice(b"BUF1");
        for (dst, v) in out[8..].chunks_exact_mut(4).zip([
            self.frames,
            self.blocks,
            self.slice,
            self.refill,
            self.min_words,
            self.fifo_errors,
            self.missed,
            self.stop,
            self.stack,
            self.polls,
            self.inputs,
            self.oled,
            self.gap,
            48_000_000,
        ]) {
            dst.copy_from_slice(&v.to_le_bytes());
        }
        Some(out)
    }
}

pub trait Feed {
    fn service(&mut self, words: u32, write: &mut dyn FnMut([i32; 2])) -> Result<bool, u8>;
}
#[cfg(feature = "live-edit64")]
type Poll<'a> = dyn FnMut(u32, &mut Pcm, u32) -> bool + 'a;
#[cfg(not(feature = "live-edit64"))]
type Poll<'a> = dyn FnMut(u32) -> bool + 'a;
pub struct Run<'a> {
    queue: Queue<'a>,
    pcm: Pcm,
    poll: &'a mut Poll<'a>,
    stats: &'a mut Stats,
    end: u32,
    next_poll: u32,
    tail: u32,
    refill_start: Option<u32>,
    last: Option<u32>,
    stopped: Option<u32>,
}

impl<'a> Run<'a> {
    pub fn prime(
        #[cfg(feature = "live-matrix64")] id: u8,
        blocks: &'a mut [Block; 2],
        stats: &'a mut Stats,
        poll: &'a mut Poll<'a>,
    ) -> Self {
        #[cfg(not(any(feature = "live-matrix64", feature = "live-edit64")))]
        let (mut pcm, end) = {
            let mut pcm = Pcm::new();
            assert!(pcm.start(Signal::Sine(1000)));
            (pcm, LIMIT)
        };
        #[cfg(feature = "live-matrix64")]
        let (mut pcm, end) = {
            let plan = matrix::plan(id).expect("fixed matrix id");
            (Pcm::new(plan), plan.frames())
        };
        #[cfg(feature = "live-edit64")]
        let (mut pcm, end) = (Pcm::new(), 96_000);
        let mut queue = Queue::new(blocks);
        while queue.ready() < 256 {
            assert_ne!(queue.refill(128, || sample(&mut pcm)), 0);
        }
        *stats = Stats {
            min_words: 32,
            blocks: 2,
            #[cfg(any(feature = "live-matrix64", feature = "live-edit64"))]
            hash: 0x811c9dc5,
            ..Default::default()
        };
        Self {
            queue,
            pcm,
            poll,
            stats,
            end,
            next_poll: 1,
            tail: 16,
            refill_start: None,
            last: None,
            stopped: None,
        }
    }
}
#[cfg(any(feature = "live-matrix64", feature = "live-edit64"))]
fn sample(pcm: &mut Pcm) -> Option<[i32; 2]> {
    pcm.next_frame()
}
#[cfg(not(any(feature = "live-matrix64", feature = "live-edit64")))]
fn sample(pcm: &mut Pcm) -> Option<[i32; 2]> {
    pcm.next_frame()
        .map(|pair| pair.map(|v| i32::from(v) * 512))
}
impl Feed for Run<'_> {
    fn service(&mut self, words: u32, write: &mut dyn FnMut([i32; 2])) -> Result<bool, u8> {
        let now = tick();
        let s = &mut self.stats;
        if let Some(prev) = self.last.replace(now) {
            s.gap = s.gap.max(elapsed(prev, now));
        }
        s.min_words = s.min_words.min(words);
        for _ in 0..((32 - words) / 2).min(4) {
            if s.frames == self.end {
                write([0, 0]);
                self.tail -= 1;
                if self.tail == 0 {
                    if let Some(t) = self.stopped {
                        s.stop = elapsed(t, tick())
                    }
                    return Ok(true);
                }
                continue;
            }
            let Ok(Some(mut pair)) = self.queue.pop() else {
                s.missed += 1;
                return Err(52);
            };
            let left = self.end - s.frames;
            #[cfg(any(feature = "live-matrix64", feature = "live-edit64"))]
            {
                // Preserve the renderer's own envelope at natural completion.
                if (cfg!(feature = "live-edit64") || self.stopped.is_some()) && left <= FADE_FRAMES
                {
                    pair = pair.map(|v| {
                        (i64::from(v) * i64::from(left - 1) / i64::from(FADE_FRAMES)) as i32
                    });
                }
                for word in pair {
                    s.hash = (s.hash ^ word as u32).wrapping_mul(0x01000193);
                }
            }
            #[cfg(not(any(feature = "live-matrix64", feature = "live-edit64")))]
            if left <= FADE_FRAMES {
                pair = pair.map(|v| ((v / 512) * (left - 1) as i32 / FADE_FRAMES as i32) * 512);
            }
            write(pair);
            s.frames += 1;
        }
        if s.frames >= self.next_poll {
            s.polls += 1;
            #[cfg(feature = "live-edit64")]
            let stop = {
                // All published and partially filled samples precede the new
                // command. Never rewind the source or mutate a queued pair.
                let produced = s.frames + (self.queue.ready() + self.queue.pending()) as u32;
                let stop = (self.poll)(s.frames, &mut self.pcm, produced);
                s.edit.capture(&self.pcm, produced);
                stop
            };
            #[cfg(not(feature = "live-edit64"))]
            let stop = (self.poll)(s.frames);
            if stop && self.stopped.is_none() {
                self.stopped = Some(tick());
                self.end = self.end.min(s.frames + FADE_FRAMES);
            }
            self.next_poll = if s.frames == self.end {
                self.end + 1
            } else {
                (s.frames + 8).min(self.end)
            };
        }
        // An early fade can end mid-block. Finish publishing that block,
        // then discard the unread suffix on teardown.
        if s.frames + (self.queue.ready() as u32) < self.end {
            let start = tick();
            #[cfg(not(feature = "live-edit64"))]
            let rendered = self.queue.refill(4, || sample(&mut self.pcm));
            // EDT1 counts paused frames exactly, including a short Stop block.
            #[cfg(feature = "live-edit64")]
            let rendered = {
                let produced = s.frames + (self.queue.ready() + self.queue.pending()) as u32;
                let mut remaining = self.end.saturating_sub(produced);
                self.queue.refill(4, || {
                    remaining = remaining.checked_sub(1)?;
                    sample(&mut self.pcm)
                })
            };
            // EOF may publish a short final block on a zero-frame call.
            if rendered > 0 || (self.refill_start.is_some() && self.queue.pending() == 0) {
                let done = tick();
                s.slice = s.slice.max(elapsed(start, done));
                let first = *self.refill_start.get_or_insert(start);
                if self.queue.pending() == 0 {
                    s.blocks += 1;
                    s.refill = s.refill.max(elapsed(first, done));
                    self.refill_start = None;
                }
            }
        }
        Ok(false)
    }
}
