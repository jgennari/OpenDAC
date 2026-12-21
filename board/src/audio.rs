//! Offline 48 kHz PCM path. Digital attenuation and zero samples make no
//! guarantees about analog mute, routing or listening level.

use opendac::signal::{Generator, Signal};

/// Left, right in playback order.
pub type Frame = [i16; 2];
/// One 10 ms refill at 48 kHz.
pub const BUFFER_FRAMES: usize = (opendac::SAMPLE_RATE / 100) as usize;
const FADE_FRAMES: u32 = opendac::SAMPLE_RATE / 100;

struct Take {
    generator: Generator,
    remaining: u32,
    stopping: bool,
    started: bool,
}

/// A single finite take. No audio is generated until an explicit start.
#[derive(Default)]
pub struct Pipeline {
    take: Option<Take>,
}

impl Pipeline {
    pub const fn new() -> Self {
        Self { take: None }
    }

    /// Reject invalid pitches and attempts to replace a playing or fading take.
    pub fn start(&mut self, signal: Signal) -> bool {
        if self.take.is_some() {
            return false;
        }
        let Some(generator) = Generator::new(signal) else {
            return false;
        };
        self.take = Some(Take {
            generator,
            remaining: signal.frames(),
            stopping: false,
            started: false,
        });
        true
    }

    /// Fade over the next 10 ms of generated frames. Already queued audio
    /// drains first. Let an earlier natural ending finish its own fade.
    pub fn stop(&mut self) {
        let Some(take) = &mut self.take else {
            return;
        };
        if !take.started {
            self.take = None;
        } else if take.remaining > FADE_FRAMES {
            take.remaining = FADE_FRAMES;
            take.stopping = true;
        }
    }

    pub fn is_active(&self) -> bool {
        self.take.is_some()
    }

    /// Overwrite every frame, returning the take length rendered before
    /// silence padding. The generator supplies the start and natural end fades.
    pub fn fill(&mut self, out: &mut [Frame]) -> usize {
        let Some(take) = &mut self.take else {
            out.fill([0; 2]);
            return 0;
        };
        let count = out.len().min(take.remaining as usize);
        let (active, padding) = out.split_at_mut(count);
        take.started |= count != 0;
        take.generator.render(active);
        padding.fill([0; 2]);

        // One eighth of the generator's 3277-count peak (409 counts).
        for frame in active {
            take.remaining -= 1;
            for sample in frame {
                *sample /= 8;
                if take.stopping {
                    *sample =
                        (i32::from(*sample) * take.remaining as i32 / FADE_FRAMES as i32) as i16;
                }
            }
        }
        if take.remaining == 0 {
            self.take = None;
        }
        count
    }
}

/// Model the observed upper-halfword placement without choosing wire timing.
pub fn expand(frame: Frame) -> [u32; 2] {
    frame.map(|sample| (sample as u16 as u32) << 16)
}

pub type SlotBuffer = [[u32; 2]; BUFFER_FRAMES];

/// Two expanded buffers (7,680 bytes of payload). Keep this mock off small
/// firmware stacks. Each consume models one completed buffer interval.
pub struct MockConsumer {
    buffers: [SlotBuffer; 2],
    head: usize,
    queued: usize,
}

impl Default for MockConsumer {
    fn default() -> Self {
        Self {
            buffers: [[[0; 2]; BUFFER_FRAMES]; 2],
            head: 0,
            queued: 0,
        }
    }
}

impl MockConsumer {
    /// Returns false without calling the producer when both buffers are busy.
    /// A short producer must overwrite its prefix and return its frame count.
    /// The rest of the interval is silence.
    pub fn refill(&mut self, produce: impl FnOnce(&mut [Frame]) -> usize) -> bool {
        if self.queued == self.buffers.len() {
            return false;
        }
        let mut pcm = [[0; 2]; BUFFER_FRAMES];
        let count = produce(&mut pcm).min(BUFFER_FRAMES);
        let tail = (self.head + self.queued) % self.buffers.len();
        let (active, padding) = self.buffers[tail].split_at_mut(count);
        for (slots, &frame) in active.iter_mut().zip(&pcm) {
            *slots = expand(frame);
        }
        padding.fill([0; 2]);
        self.queued += 1;
        true
    }

    /// Returns false on underrun and overwrites the entire destination
    /// with silence so a missed refill never replays a previous buffer.
    pub fn consume(&mut self, out: &mut SlotBuffer) -> bool {
        if self.queued == 0 {
            out.fill([0; 2]);
            return false;
        }
        out.copy_from_slice(&self.buffers[self.head]);
        self.head = (self.head + 1) % self.buffers.len();
        self.queued -= 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_until_valid_start_and_after_natural_end() {
        let mut pipe = Pipeline::default();
        let mut out = [[42; 2]; 501];
        pipe.stop();
        assert!(!pipe.start(Signal::Sine(0)));
        assert_eq!(pipe.fill(&mut out), 0);
        assert_eq!(out, [[0; 2]; 501]);

        let signal = Signal::Right;
        assert!(pipe.start(signal));
        let mut left = signal.frames() as usize;
        while left > out.len() {
            assert_eq!(pipe.fill(&mut out), out.len());
            left -= out.len();
        }
        pipe.stop();
        out.fill([42; 2]);
        assert_eq!(pipe.fill(&mut out), left);
        assert!(out[..left].iter().any(|&[_, r]| r != 0));
        assert!(out.iter().all(|&[l, _]| l == 0));
        assert!(out[left - 1..].iter().all(|&f| f == [0; 2]));
        assert!(!pipe.is_active());
        assert_eq!(pipe.fill(&mut out), 0);
        assert_eq!(out, [[0; 2]; 501]);
    }

    #[test]
    fn cancellation_before_first_frame_stays_silent() {
        let mut pipe = Pipeline::new();
        assert!(pipe.start(Signal::Sine(1000)));
        assert_eq!(pipe.fill(&mut []), 0);
        pipe.stop();
        assert!(!pipe.is_active());
        let mut out = [[42; 2]; BUFFER_FRAMES];
        assert_eq!(pipe.fill(&mut out), 0);
        assert_eq!(out, [[0; 2]; BUFFER_FRAMES]);
    }

    #[test]
    fn fragmented_fills_match_generator_and_stop_envelope() {
        let mut pipe = Pipeline::new();
        let signal = Signal::AntiPhase;
        assert!(pipe.start(signal));
        let mut expected = [[0; 2]; 1500];
        Generator::new(signal).unwrap().render(&mut expected);
        let mut actual = [[42; 2]; 1500];
        let (playing, stopping) = actual.split_at_mut(997);
        assert_eq!(pipe.fill(&mut []), 0);
        for part in playing.chunks_mut(37) {
            assert_eq!(pipe.fill(part), part.len());
        }
        assert!(!pipe.start(Signal::White));
        pipe.stop();
        assert!(!pipe.start(Signal::Pink));
        let mut rendered = 0;
        for part in stopping.chunks_mut(13) {
            pipe.stop();
            rendered += pipe.fill(part);
        }
        assert_eq!(rendered, 480);
        assert!(!pipe.is_active());
        for (i, [l, r]) in expected.into_iter().enumerate() {
            let gain = (1476 - i as i32).clamp(0, 480);
            let scale = |s: i16| (i32::from(s / 8) * gain / 480) as i16;
            assert_eq!(actual[i], [scale(l), scale(r)]);
        }
        assert_eq!(actual[0], [0; 2]);
        assert_eq!(actual[492], [409, -409]);
        assert!(pipe.start(signal));
        let mut restart = [[0; 2]; 997];
        pipe.fill(&mut restart);
        assert_eq!(restart, actual[..997]);
    }

    #[test]
    fn slots_keep_channel_order_sign_and_zero_low_bits() {
        assert_eq!(expand([i16::MIN, i16::MAX]), [0x8000_0000, 0x7fff_0000]);
        assert_eq!(expand([1, -1]), [0x0001_0000, 0xffff_0000]);
        assert_eq!(size_of::<[SlotBuffer; 2]>(), 7680);
    }

    #[test]
    fn stalled_consumer_preserves_order_and_underrun_clears_output() {
        let mut sink = MockConsumer::default();
        let mut pipe = Pipeline::new();
        assert!(pipe.start(Signal::Pink));
        assert!(sink.refill(|pcm| pipe.fill(pcm)));
        assert!(sink.refill(|pcm| pipe.fill(pcm)));
        assert!(!sink.refill(|_| panic!("producer advanced while full")));

        let mut reference = Pipeline::new();
        assert!(reference.start(Signal::Pink));
        let mut expected = [[0; 2]; BUFFER_FRAMES];
        let mut out = [[0; 2]; BUFFER_FRAMES];
        for i in 0..3 {
            assert!(sink.consume(&mut out));
            reference.fill(&mut expected);
            assert_eq!(out, expected.map(expand));
            if i == 0 {
                assert!(sink.refill(|pcm| pipe.fill(pcm)));
            }
        }
        assert!(!sink.consume(&mut out));
        assert_eq!(out, [[0; 2]; BUFFER_FRAMES]);
        assert!(sink.refill(|pcm| {
            pcm.fill([-1, 2]);
            1
        }));
        assert!(sink.consume(&mut out));
        assert_eq!(out[0], expand([-1, 2]));
        assert!(out[1..].iter().all(|&f| f == [0; 2]));
    }
}
