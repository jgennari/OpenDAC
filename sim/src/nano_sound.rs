//! Host playback of the virtual Nano's interleaved stereo PCM.

use std::collections::VecDeque;

const RATE: u32 = echolab::SAMPLE_RATE;
const MAX_FRAMES: usize = RATE as usize / 10;
const ATTENUATION: i16 = 4;
const SUPPORTED_RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];

#[derive(Default)]
pub struct NanoSound {
    output: Option<backend::Output>,
    resampler: Resampler,
}

impl NanoSound {
    /// Queue stereo PCM already at the fixed 48 kHz host sink rate.
    #[allow(dead_code)]
    pub fn push(&mut self, pcm: Vec<i16>) -> Result<(), String> {
        self.push_at(RATE, pcm)
    }

    /// Queue stereo PCM at a native Nano playback rate, resampling once to 48 kHz.
    pub fn push_at(&mut self, rate_hz: u32, pcm: Vec<i16>) -> Result<(), String> {
        let pcm = self.resample_at(rate_hz, &pcm)?;
        if pcm.is_empty() {
            return Ok(());
        }

        if let Some(output) = &mut self.output {
            output.push(&pcm)
        } else {
            self.output = Some(backend::Output::open(&pcm)?);
            Ok(())
        }
    }

    pub fn stop(&mut self) {
        self.output = None;
        self.resampler.reset();
    }

    fn resample_at(&mut self, rate_hz: u32, pcm: &[i16]) -> Result<Vec<i16>, String> {
        if !SUPPORTED_RATES.contains(&rate_hz) {
            return Err(format!("Unsupported Nano audio rate: {rate_hz} Hz"));
        }
        if pcm.is_empty() {
            return Ok(Vec::new());
        }
        if !pcm.len().is_multiple_of(2) {
            return Err("Nano audio needs complete stereo frames".into());
        }
        Ok(self.resampler.push(rate_hz, pcm))
    }
}

/// Streaming stereo resampler with a shared fractional phase across pushes.
struct Resampler {
    source_rate: Option<u32>,
    position: u64,
    received: u64,
    pending: VecDeque<[i16; 2]>,
}

impl Default for Resampler {
    fn default() -> Self {
        Self {
            source_rate: None,
            position: 0,
            received: 0,
            pending: VecDeque::with_capacity(2),
        }
    }
}

impl Resampler {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn push(&mut self, rate_hz: u32, pcm: &[i16]) -> Vec<i16> {
        debug_assert!(SUPPORTED_RATES.contains(&rate_hz));
        if self.source_rate != Some(rate_hz) {
            self.reset();
            self.source_rate = Some(rate_hz);
        }

        let mut output = VecDeque::with_capacity(MAX_FRAMES);
        for frame in pcm.chunks_exact(2) {
            self.received += 1;
            self.pending.push_back([frame[0], frame[1]]);
            while let Some(sample) = self.next(rate_hz) {
                if output.len() == MAX_FRAMES {
                    output.pop_front();
                }
                output.push_back(sample);
            }
            debug_assert!(self.pending.len() <= 2);
        }

        let mut pcm = Vec::with_capacity(output.len() * 2);
        for [left, right] in output {
            pcm.push(left);
            pcm.push(right);
        }
        pcm
    }

    fn next(&mut self, rate_hz: u32) -> Option<[i16; 2]> {
        let index = self.position / u64::from(RATE);
        while !self.pending.is_empty() && self.received - (self.pending.len() as u64) < index {
            self.pending.pop_front();
        }
        let current = *self.pending.front()?;
        let phase = self.position % u64::from(RATE);
        let frame = if phase == 0 {
            current
        } else {
            let next = *self.pending.get(1)?;
            let phase = phase as u32;
            [
                interpolate(current[0], next[0], phase),
                interpolate(current[1], next[1], phase),
            ]
        };
        self.position += u64::from(rate_hz);
        Some(frame)
    }
}

fn interpolate(current: i16, next: i16, phase: u32) -> i16 {
    let current = i64::from(current);
    let delta = i64::from(next) - current;
    let numerator = delta * i64::from(phase);
    let denominator = i64::from(RATE);
    let offset = if numerator >= 0 {
        (numerator + denominator / 2) / denominator
    } else {
        (numerator - denominator / 2) / denominator
    };
    (current + offset).clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod backend {
    use super::{ATTENUATION, MAX_FRAMES, RATE};
    use echolab_sim::DesktopSound;
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex},
    };

    const FRAMES: usize = RATE as usize / 100;
    const PREFILL_BLOCKS: usize = 3;

    struct Buffer {
        frames: VecDeque<[i16; 2]>,
        waiting: usize,
    }

    impl Default for Buffer {
        fn default() -> Self {
            Self {
                frames: VecDeque::with_capacity(MAX_FRAMES),
                waiting: PREFILL_BLOCKS,
            }
        }
    }

    impl Buffer {
        fn push(&mut self, pcm: &[i16]) {
            // If either clock gets ahead, keep only the newest audio.
            let pcm = &pcm[pcm.len().saturating_sub(2 * MAX_FRAMES)..];
            let overflow = (self.frames.len() + pcm.len() / 2).saturating_sub(MAX_FRAMES);
            self.frames.drain(..overflow);
            self.frames.extend(
                pcm.chunks_exact(2)
                    .map(|pair| [pair[0] / ATTENUATION, pair[1] / ATTENUATION]),
            );
        }

        fn render(&mut self, block: &mut [[i16; 2]; FRAMES]) {
            block.fill([0; 2]);
            if self.frames.is_empty() {
                self.waiting = PREFILL_BLOCKS;
                return;
            }
            // Refill after an underrun. Limit the wait so a short sound still plays
            // when the guest produces no more PCM.
            if self.frames.len() < PREFILL_BLOCKS * FRAMES && self.waiting > 0 {
                self.waiting -= 1;
                return;
            }
            let count = self.frames.len().min(FRAMES);
            for (dst, src) in block.iter_mut().zip(self.frames.drain(..count)) {
                *dst = src;
            }
            self.waiting = if count < FRAMES { PREFILL_BLOCKS } else { 0 };
        }
    }

    pub(super) struct Output {
        sound: DesktopSound,
        buffer: Arc<Mutex<Buffer>>,
    }

    impl Output {
        pub(super) fn open(pcm: &[i16]) -> Result<Self, String> {
            let mut buffer = Buffer::default();
            buffer.push(pcm);
            let buffer = Arc::new(Mutex::new(buffer));
            let renderer = buffer.clone();
            let sound = DesktopSound::open_pcm(move |block| {
                // The audio callback never waits for the producer.
                if let Ok(mut buffer) = renderer.try_lock() {
                    buffer.render(block);
                } else {
                    block.fill([0; 2]);
                }
            })?;
            Ok(Self { sound, buffer })
        }

        pub(super) fn push(&mut self, pcm: &[i16]) -> Result<(), String> {
            self.sound.running()?;
            self.buffer
                .lock()
                .map_err(|_| "Nano audio buffer failed")?
                .push(pcm);
            Ok(())
        }
    }

    #[cfg(test)]
    #[test]
    fn pcm_buffer_bounds_and_refills() {
        let mut buffer = Buffer::default();
        buffer.push(&[i16::MIN, i16::MAX]);
        let mut block = [[0; 2]; FRAMES];
        for _ in 0..PREFILL_BLOCKS {
            buffer.render(&mut block);
            assert_eq!(block, [[0; 2]; FRAMES]);
        }
        buffer.render(&mut block);
        assert_eq!(block[0], [-8192, 8191]);
        assert_eq!(block[1..], [[0; 2]; FRAMES - 1]);

        buffer.push(&vec![32; MAX_FRAMES * 2]);
        buffer.push(&vec![-64; (MAX_FRAMES + 1) * 2]);
        assert_eq!(buffer.frames.len(), MAX_FRAMES);
        buffer.render(&mut block);
        assert_eq!(block, [[-16; 2]; FRAMES]);
        buffer.push(&[16, 32].repeat(FRAMES + 1));
        assert_eq!(buffer.frames.len(), MAX_FRAMES);
        assert_eq!(buffer.frames.back(), Some(&[4, 8]));
    }
}

#[cfg(target_arch = "wasm32")]
mod backend {
    use super::{ATTENUATION, MAX_FRAMES, RATE};
    use echolab_sim::DesktopSound;
    use std::{cell::Cell, rc::Rc};
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};
    use wasm_bindgen_futures::{JsFuture, spawn_local};
    use web_sys::{
        AudioContext, AudioContextState, AudioScheduledSourceNode, Event, GainNode, Window,
    };

    const LEAD: f64 = 0.030;
    const MAX_NODES: usize = 32;
    const GESTURES: [&str; 2] = ["click", "keydown"];

    struct Unlock {
        window: Window,
        callback: Closure<dyn FnMut(Event)>,
    }

    impl Unlock {
        fn listen(context: &AudioContext) -> Result<Self, JsValue> {
            let context = context.clone();
            let resuming = Rc::new(Cell::new(false));
            let unlock = Self {
                window: web_sys::window().ok_or("Web Audio requires a browser window")?,
                callback: Closure::new(move |event: Event| {
                    if event.is_trusted()
                        && context.state() == AudioContextState::Suspended
                        && !resuming.get()
                    {
                        resume(&context, resuming.clone());
                    }
                }),
            };
            for event in GESTURES {
                unlock.window.add_event_listener_with_callback_and_bool(
                    event,
                    unlock.callback.as_ref().unchecked_ref(),
                    true,
                )?;
            }
            Ok(unlock)
        }
    }

    impl Drop for Unlock {
        fn drop(&mut self) {
            for event in GESTURES {
                let _ = self.window.remove_event_listener_with_callback_and_bool(
                    event,
                    self.callback.as_ref().unchecked_ref(),
                    true,
                );
            }
        }
    }

    fn resume(context: &AudioContext, pending: Rc<Cell<bool>>) {
        if let Ok(promise) = context.resume() {
            pending.set(true);
            // A browser can reject autoplay. A later trusted gesture can retry.
            spawn_local(async move {
                let _ = JsFuture::from(promise).await;
                pending.set(false);
            });
        }
    }

    struct Scheduled {
        source: AudioScheduledSourceNode,
        end: f64,
    }

    pub(super) struct Output {
        context: AudioContext,
        gain: GainNode,
        nodes: Vec<Scheduled>,
        next: f64,
        _unlock: Unlock,
    }

    impl Output {
        pub(super) fn open(pcm: &[i16]) -> Result<Self, String> {
            Self::start(pcm).map_err(error_message)
        }

        fn start(pcm: &[i16]) -> Result<Self, JsValue> {
            let context = DesktopSound::pcm_context()?;
            let unlock = Unlock::listen(&context)?;
            let gain = context.create_gain()?;
            gain.gain().set_value(1.0 / f32::from(ATTENUATION));
            gain.connect_with_audio_node(&context.destination())?;
            let mut output = Self {
                context,
                gain,
                nodes: Vec::with_capacity(MAX_NODES),
                next: 0.0,
                _unlock: unlock,
            };
            if output.context.state() == AudioContextState::Suspended {
                resume(&output.context, Rc::default());
            }
            output.schedule(pcm)?;
            Ok(output)
        }

        pub(super) fn push(&mut self, pcm: &[i16]) -> Result<(), String> {
            self.schedule(pcm).map_err(error_message)
        }

        fn schedule(&mut self, pcm: &[i16]) -> Result<(), JsValue> {
            if self.context.state() == AudioContextState::Closed {
                return Err("Web Audio context closed".into());
            }
            // While autoplay is blocked, skip PCM until the context can advance.
            if self.context.state() != AudioContextState::Running {
                return Ok(());
            }

            let now = self.context.current_time();
            self.nodes.retain(|node| {
                if node.end > now {
                    true
                } else {
                    let _ = node.source.disconnect();
                    false
                }
            });
            if self.nodes.len() == MAX_NODES {
                return Ok(());
            }
            let when = if self.next <= now {
                now + LEAD
            } else {
                self.next
            };
            let capacity = MAX_FRAMES.saturating_sub(((when - now) * f64::from(RATE)) as usize);
            let frames = capacity.min(pcm.len() / 2);
            if frames == 0 {
                return Ok(());
            }

            let buffer = self.context.create_buffer(2, frames as u32, RATE as f32)?;
            let mut channel = Vec::with_capacity(frames);
            let pcm = &pcm[pcm.len() - frames * 2..];
            for index in 0..2 {
                channel.clear();
                channel.extend(
                    pcm.chunks_exact(2)
                        .map(|pair| f32::from(pair[index]) / 32768.0),
                );
                buffer.copy_to_channel(&channel, index as i32)?;
            }
            let source = self.context.create_buffer_source()?;
            source.set_buffer(Some(&buffer));
            source.connect_with_audio_node(&self.gain)?;
            if let Err(error) = source.start_with_when(when) {
                let _ = source.disconnect();
                return Err(error);
            }
            self.next = when + buffer.duration();
            self.nodes.push(Scheduled {
                source: source.into(),
                end: self.next,
            });
            Ok(())
        }
    }

    impl Drop for Output {
        fn drop(&mut self) {
            let _ = self.gain.disconnect();
            for node in self.nodes.drain(..) {
                let _ = node.source.stop();
                let _ = node.source.disconnect();
            }
        }
    }

    fn error_message(error: JsValue) -> String {
        format!("Cannot play Nano audio: {error:?}")
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "windows",
    target_arch = "wasm32"
)))]
mod backend {
    pub(super) struct Output;

    impl Output {
        pub(super) fn open(_: &[i16]) -> Result<Self, String> {
            Err("Nano audio is unavailable on this target".into())
        }

        pub(super) fn push(&mut self, _: &[i16]) -> Result<(), String> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(count: usize, mut sample: impl FnMut(usize) -> [i16; 2]) -> Vec<i16> {
        let mut pcm = Vec::with_capacity(count * 2);
        for index in 0..count {
            let [left, right] = sample(index);
            pcm.push(left);
            pcm.push(right);
        }
        pcm
    }

    fn resample(sound: &mut NanoSound, rate_hz: u32, pcm: &[i16]) -> Vec<[i16; 2]> {
        let output = sound.resample_at(rate_hz, pcm).unwrap();
        assert!(output.len().is_multiple_of(2));
        output
            .chunks_exact(2)
            .map(|frame| [frame[0], frame[1]])
            .collect()
    }

    #[test]
    fn forty_eight_khz_passes_stereo_frames_through() {
        let source = frames(8, |index| {
            let sample = index as i16;
            [sample * 3 - 7, -sample * 5]
        });
        let expected: Vec<_> = source
            .chunks_exact(2)
            .map(|frame| [frame[0], frame[1]])
            .collect();
        let mut sound = NanoSound::default();
        let first = resample(&mut sound, 48_000, &source[..6]);
        let second = resample(&mut sound, 48_000, &source[6..]);
        assert_eq!(first.as_slice(), &expected[..3]);
        assert_eq!(second.as_slice(), &expected[3..]);
    }

    #[test]
    fn ninety_six_khz_decimates_exactly_by_two() {
        let source = frames(4_800, |index| {
            let angle = std::f64::consts::TAU * index as f64 / 96.0;
            [
                (angle.sin() * 16_000.0).round() as i16,
                (angle.cos() * 16_000.0).round() as i16,
            ]
        });
        let expected: Vec<_> = source
            .chunks_exact(2)
            .step_by(2)
            .map(|frame| [frame[0], frame[1]])
            .collect();
        let mut sound = NanoSound::default();
        let output = resample(&mut sound, 96_000, &source);
        assert_eq!(output, expected);
        assert_eq!(output.len(), 2_400);
        // The 1 kHz tone keeps its 1 kHz pitch: 96 samples per cycle at 96 kHz
        // become 48 samples per cycle at 48 kHz.
        for (later, earlier) in output[48..].iter().zip(&output) {
            assert!(later[0].abs_diff(earlier[0]) <= 1);
            assert!(later[1].abs_diff(earlier[1]) <= 1);
        }
    }

    #[test]
    fn forty_four_one_khz_resamples_continuously_across_pushes() {
        let source = frames(4_410, |index| [index as i16, -(index as i16) / 2]);
        let mut whole = NanoSound::default();
        let expected = resample(&mut whole, 44_100, &source);
        assert!(
            (expected.len() as isize - 4_800).abs() <= 2,
            "expected about 4800 frames, got {}",
            expected.len()
        );
        assert_eq!(expected.first(), Some(&[0, 0]));
        for pair in expected.windows(2) {
            assert!(pair[0][0] <= pair[1][0], "non-monotonic output");
            assert!(pair[1][0] - pair[0][0] <= 1, "discontinuous output");
        }

        let mut split = NanoSound::default();
        let mut actual = Vec::new();
        for chunk in source.chunks(2 * 997) {
            actual.extend(resample(&mut split, 44_100, chunk));
        }
        assert_eq!(actual, expected);
    }

    #[test]
    fn eighty_eight_two_khz_resamples_to_48khz() {
        let source = frames(8_820, |index| [index as i16, 10_000]);
        let mut sound = NanoSound::default();
        let output = resample(&mut sound, 88_200, &source);
        assert_eq!(output.len(), 4_800);
        assert_eq!(output[0], [0, 10_000]);
        assert_eq!(output[1], [2, 10_000]);
        assert_eq!(output.last().map(|frame| frame[0]), Some(8_818));
        assert!(output.windows(2).all(|pair| pair[0][0] <= pair[1][0]));
    }

    #[test]
    fn empty_and_incomplete_input_leave_output_closed() {
        let mut sound = NanoSound::default();
        assert!(sound.push(Vec::new()).is_ok());
        assert!(sound.push_at(44_100, Vec::new()).is_ok());
        assert!(sound.push(vec![1]).is_err());
        assert!(sound.push_at(44_100, vec![1, 2, 3]).is_err());
        assert!(sound.push_at(22_050, vec![1, 2]).is_err());
        assert!(sound.push_at(32_000, vec![1, 2]).is_err());
        assert!(sound.push_at(22_050, Vec::new()).is_err());
        assert!(sound.output.is_none());
        assert!(sound.resampler.source_rate.is_none());
        assert_eq!(sound.resampler.position, 0);
        assert!(sound.resampler.pending.is_empty());
        sound.stop();
        assert!(sound.output.is_none());
    }

    #[test]
    fn stop_resets_state_for_a_clean_restart() {
        let mut sound = NanoSound::default();
        let before = resample(&mut sound, 96_000, &[9, 9]);
        assert_eq!(before, vec![[9, 9]]);
        sound.stop();
        assert!(sound.output.is_none());
        assert!(sound.resampler.source_rate.is_none());
        assert_eq!(sound.resampler.position, 0);
        assert_eq!(sound.resampler.received, 0);
        assert!(sound.resampler.pending.is_empty());

        // A clean start takes source frames 0 and 2, not indices offset by the
        // pre-stop stream.
        let restarted = resample(&mut sound, 96_000, &[10, 20, 30, 40, 50, 60, 70, 80]);
        assert_eq!(restarted, vec![[10, 20], [50, 60]]);
    }

    #[test]
    fn resampler_bounds_pending_and_output() {
        let source = frames(MAX_FRAMES * 3, |index| {
            let sample = index as i16;
            [sample, -sample]
        });
        let mut sound = NanoSound::default();
        let output = resample(&mut sound, 48_000, &source);
        assert_eq!(output.len(), MAX_FRAMES);
        for (offset, frame) in output.iter().enumerate() {
            let sample = (MAX_FRAMES * 2 + offset) as i16;
            assert_eq!(*frame, [sample, -sample]);
        }
        assert!(sound.resampler.pending.len() <= 2);
    }
}
