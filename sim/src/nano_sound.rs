//! Host playback of the virtual Nano's interleaved stereo PCM.

use std::collections::VecDeque;

const RATE: u32 = opendac::SAMPLE_RATE;
// Both backends keep scheduler jitter below the buffer limit while leaving
// room for the last guest quantum and resampler tail.
pub(crate) const MAX_FRAMES: usize = RATE as usize / 4;
#[cfg(not(target_arch = "wasm32"))]
const PREFILL_FRAMES: usize = RATE as usize * 150 / 1000;
#[cfg(target_arch = "wasm32")]
const PREFILL_FRAMES: usize = RATE as usize * 200 / 1000;
const SUPPORTED_RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];

#[derive(Default)]
pub struct NanoSound {
    output: Option<backend::Output>,
    resampler: Resampler,
    #[cfg(all(test, not(target_arch = "wasm32")))]
    callback: Option<TestCallback>,
}

impl NanoSound {
    /// Queue stereo PCM already at the fixed 48 kHz host sink rate.
    #[allow(dead_code)]
    pub fn push(&mut self, pcm: Vec<i16>) -> Result<(), String> {
        self.push_at(RATE, pcm)
    }

    /// Queue stereo PCM at a native Nano playback rate, resampling once to 48 kHz.
    pub fn push_at(&mut self, rate_hz: u32, pcm: Vec<i16>) -> Result<(), String> {
        validate_pcm(rate_hz, &pcm)?;
        if pcm.is_empty() {
            return Ok(());
        }
        if self
            .resampler
            .source_rate
            .is_some_and(|rate| rate != rate_hz)
        {
            self.finish()?;
        }
        if rate_hz == RATE {
            return self.enqueue(&pcm);
        }
        let pcm = self.resampler.push(rate_hz, &pcm);
        self.enqueue(&pcm)
    }

    fn enqueue(&mut self, pcm: &[i16]) -> Result<(), String> {
        if pcm.is_empty() {
            return Ok(());
        }
        #[cfg(all(test, not(target_arch = "wasm32")))]
        if let Some(callback) = &self.callback {
            return callback.push(pcm);
        }
        if self.output.is_none() {
            self.output = Some(backend::Output::open()?);
        }
        self.output.as_mut().unwrap().push(pcm)
    }

    pub fn queued(&self) -> usize {
        #[cfg(all(test, not(target_arch = "wasm32")))]
        if let Some(callback) = &self.callback {
            return callback.queued();
        }
        self.output.as_ref().map_or(0, backend::Output::queued)
    }

    pub fn service(&mut self) -> Result<(), String> {
        if let Some(output) = &mut self.output {
            output.service()?;
        }
        Ok(())
    }

    pub fn finish(&mut self) -> Result<(), String> {
        let tail = self.resampler.finish();
        self.enqueue(&tail)?;
        #[cfg(all(test, not(target_arch = "wasm32")))]
        if let Some(callback) = &self.callback {
            callback.finish();
        }
        if let Some(output) = &mut self.output {
            output.finish()?;
        }
        Ok(())
    }

    #[cfg(target_arch = "wasm32")]
    pub fn prepare(&mut self) -> Result<(), String> {
        if self.output.is_none() {
            self.output = Some(backend::Output::open()?);
        }
        self.output.as_mut().unwrap().resume();
        Ok(())
    }

    pub fn stop(&mut self) {
        self.output = None;
        self.resampler.reset();
        #[cfg(all(test, not(target_arch = "wasm32")))]
        if let Some(callback) = &self.callback {
            callback.stop();
        }
    }
}

fn validate_pcm(rate_hz: u32, pcm: &[i16]) -> Result<(), String> {
    if !SUPPORTED_RATES.contains(&rate_hz) {
        return Err(format!("Unsupported Nano audio rate: {rate_hz} Hz"));
    }
    if !pcm.len().is_multiple_of(2) {
        return Err("Nano audio needs complete stereo frames".into());
    }
    Ok(())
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

        if rate_hz == RATE {
            return pcm.to_vec();
        }
        let mut output =
            Vec::with_capacity((pcm.len() / 2 * RATE as usize).div_ceil(rate_hz as usize) * 2);
        for frame in pcm.chunks_exact(2) {
            self.received += 1;
            self.pending.push_back([frame[0], frame[1]]);
            while let Some(sample) = self.next(rate_hz) {
                output.extend_from_slice(&sample);
            }
            debug_assert!(self.pending.len() <= 2);
        }

        output
    }

    fn finish(&mut self) -> Vec<i16> {
        let mut tail = Vec::new();
        if let Some(rate) = self.source_rate {
            while self.position / u64::from(RATE) < self.received {
                tail.extend(self.pending.back().copied().unwrap());
                self.position += u64::from(rate);
            }
        }
        self.reset();
        tail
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

#[cfg(not(target_arch = "wasm32"))]
mod native_buffer {
    use super::{MAX_FRAMES, PREFILL_FRAMES, RATE};
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*};

    pub const FRAMES: usize = RATE as usize / 100;
    // Keep slot indexing coherent even when the frame cursors wrap.
    const CAPACITY: usize = MAX_FRAMES.next_power_of_two();

    /// The worker publishes complete spans to one device callback.
    pub struct Buffer {
        frames: Box<[AtomicU32]>,
        read: AtomicUsize,
        written: AtomicUsize,
        finished: AtomicBool,
    }

    impl Default for Buffer {
        fn default() -> Self {
            Self {
                frames: (0..CAPACITY).map(|_| AtomicU32::new(0)).collect(),
                read: AtomicUsize::new(0),
                written: AtomicUsize::new(0),
                finished: AtomicBool::new(false),
            }
        }
    }

    impl Buffer {
        // Only the producer calls push, queued and finish.
        pub fn queued(&self) -> usize {
            self.written
                .load(Relaxed)
                .wrapping_sub(self.read.load(Acquire))
        }

        pub fn push(&self, pcm: &[i16]) -> Result<(), String> {
            let count = pcm.len() / 2;
            if self.queued() + count > MAX_FRAMES {
                return Err("Nano audio queue overflow".into());
            }
            let written = self.written.load(Relaxed);
            for (index, pair) in pcm.chunks_exact(2).enumerate() {
                let left = pair[0] as u16;
                let right = pair[1] as u16;
                let packed = u32::from(left) | (u32::from(right) << 16);
                self.frames[written.wrapping_add(index) & (CAPACITY - 1)].store(packed, Relaxed);
            }
            self.written.store(written.wrapping_add(count), Release);
            self.finished.store(false, Release);
            Ok(())
        }

        pub fn finish(&self) {
            self.finished.store(true, Release);
        }

        // Only the callback calls render and owns its prefill state.
        pub fn render(&self, primed: &mut bool, block: &mut [[i16; 2]; FRAMES]) -> (usize, bool) {
            block.fill([0; 2]);
            let finished = self.finished.load(Acquire);
            let read = self.read.load(Relaxed);
            let queued = self.written.load(Acquire).wrapping_sub(read);
            if !*primed && !finished && queued < PREFILL_FRAMES {
                return (queued, false);
            }
            let count = queued.min(FRAMES);
            for (index, frame) in block[..count].iter_mut().enumerate() {
                let packed = self.frames[read.wrapping_add(index) & (CAPACITY - 1)].load(Relaxed);
                *frame = [packed as i16, (packed >> 16) as i16];
            }
            self.read.store(read.wrapping_add(count), Release);
            let underrun = *primed && !finished && count < FRAMES;
            *primed = count == FRAMES;
            (queued, underrun)
        }
    }

    #[cfg(test)]
    #[test]
    fn pcm_buffer_bounds_and_refills() {
        let buffer = Buffer::default();
        let mut primed = false;
        buffer.push(&[i16::MIN, i16::MAX]).unwrap();
        let mut block = [[0; 2]; FRAMES];
        buffer.render(&mut primed, &mut block);
        assert_eq!(block, [[0; 2]; FRAMES]);
        buffer.finish();
        buffer.render(&mut primed, &mut block);
        assert_eq!(block[0], [i16::MIN, i16::MAX]);
        assert_eq!(block[1..], [[0; 2]; FRAMES - 1]);

        buffer.push(&vec![32; MAX_FRAMES * 2]).unwrap();
        assert!(buffer.push(&[-64; 2]).is_err());
        assert_eq!(buffer.queued(), MAX_FRAMES);
        buffer.render(&mut primed, &mut block);
        assert_eq!(block, [[32; 2]; FRAMES]);
        buffer.push(&[16, 32].repeat(FRAMES)).unwrap();
        assert_eq!(buffer.queued(), MAX_FRAMES);
        for _ in 0..MAX_FRAMES / FRAMES {
            buffer.render(&mut primed, &mut block);
        }
        assert_eq!(block, [[16, 32]; FRAMES]);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[derive(Default)]
struct TestSink {
    buffer: Option<native_buffer::Buffer>,
    primed: bool,
    underruns: usize,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[derive(Clone, Default)]
pub struct TestCallback(std::sync::Arc<std::sync::Mutex<TestSink>>);

#[cfg(all(test, not(target_arch = "wasm32")))]
impl TestCallback {
    pub fn sound(self) -> NanoSound {
        NanoSound {
            callback: Some(self),
            ..NanoSound::default()
        }
    }

    fn push(&self, pcm: &[i16]) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .buffer
            .get_or_insert_with(Default::default)
            .push(pcm)
    }

    fn queued(&self) -> usize {
        self.0
            .lock()
            .unwrap()
            .buffer
            .as_ref()
            .map_or(0, native_buffer::Buffer::queued)
    }

    fn finish(&self) {
        if let Some(buffer) = &self.0.lock().unwrap().buffer {
            buffer.finish();
        }
    }

    fn stop(&self) {
        let mut sink = self.0.lock().unwrap();
        sink.buffer = None;
        sink.primed = false;
    }

    pub fn render(&self) -> ([[i16; 2]; native_buffer::FRAMES], usize, usize) {
        let mut sink = self.0.lock().unwrap();
        let TestSink {
            buffer,
            primed,
            underruns,
        } = &mut *sink;
        let mut block = [[0; 2]; native_buffer::FRAMES];
        let (queued, missed) = buffer
            .as_ref()
            .map_or((0, false), |buffer| buffer.render(primed, &mut block));
        *underruns += usize::from(missed);
        (block, queued, *underruns)
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod backend {
    use super::native_buffer::Buffer;
    use opendac_sim::DesktopSound;
    use std::sync::Arc;

    pub(super) struct Output {
        sound: DesktopSound,
        buffer: Arc<Buffer>,
    }

    impl Output {
        pub(super) fn open() -> Result<Self, String> {
            let buffer = Arc::new(Buffer::default());
            let renderer = buffer.clone();
            let mut primed = false;
            let sound = DesktopSound::open_pcm(move |block| {
                renderer.render(&mut primed, block);
            })?;
            Ok(Self { sound, buffer })
        }

        pub(super) fn queued(&self) -> usize {
            self.buffer.queued()
        }

        pub(super) fn push(&mut self, pcm: &[i16]) -> Result<(), String> {
            self.buffer.push(pcm)
        }

        pub(super) fn service(&mut self) -> Result<(), String> {
            self.sound.running().map(|_| ())
        }

        pub(super) fn finish(&mut self) -> Result<(), String> {
            self.buffer.finish();
            Ok(())
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod backend {
    use super::{MAX_FRAMES, PREFILL_FRAMES, RATE};
    use opendac_sim::DesktopSound;
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};
    use wasm_bindgen_futures::{JsFuture, spawn_local};
    use web_sys::{
        AudioContext, AudioContextState, AudioScheduledSourceNode, Event, GainNode, Window,
    };

    const LEAD: f64 = 0.010;
    const BATCH_FRAMES: usize = RATE as usize * 12 / 1000;
    const MAX_NODES: usize = 32;
    const _: () = assert!(BATCH_FRAMES * MAX_NODES >= MAX_FRAMES);
    const _: () = assert!(PREFILL_FRAMES <= MAX_FRAMES);
    const GESTURES: [&str; 2] = ["click", "keydown"];

    struct Unlock {
        window: Window,
        callback: Closure<dyn FnMut(Event)>,
    }

    impl Unlock {
        fn listen(context: &AudioContext) -> Result<Self, JsValue> {
            let context = context.clone();
            let unlock = Self {
                window: web_sys::window().ok_or("Web Audio requires a browser window")?,
                callback: Closure::new(move |event: Event| {
                    if event.is_trusted() {
                        resume(&context);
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

    fn resume(context: &AudioContext) {
        if context.state() == AudioContextState::Suspended
            && let Ok(promise) = context.resume()
        {
            // A request before user activation can remain pending. A later
            // trusted gesture must still call resume directly.
            spawn_local(async move {
                let _ = JsFuture::from(promise).await;
            });
        }
    }

    struct Scheduled {
        source: AudioScheduledSourceNode,
        start: f64,
        end: f64,
    }

    pub(super) struct Output {
        context: AudioContext,
        gain: GainNode,
        nodes: Vec<Scheduled>,
        next: f64,
        pending: Vec<i16>,
        finished: bool,
        _unlock: Unlock,
    }

    impl Output {
        pub(super) fn open() -> Result<Self, String> {
            Self::start().map_err(error_message)
        }

        fn start() -> Result<Self, JsValue> {
            let context = DesktopSound::pcm_context()?;
            let unlock = Unlock::listen(&context)?;
            let gain = context.create_gain()?;
            // Host PCM already includes the guest codec’s volume.
            gain.connect_with_audio_node(&context.destination())?;
            Ok(Self {
                context,
                gain,
                nodes: Vec::with_capacity(MAX_NODES),
                next: 0.0,
                pending: Vec::with_capacity(BATCH_FRAMES * 4),
                finished: false,
                _unlock: unlock,
            })
        }

        pub(super) fn resume(&self) {
            resume(&self.context);
        }

        pub(super) fn queued(&self) -> usize {
            let now = self.context.current_time();
            let start = self
                .nodes
                .iter()
                .find(|node| node.end > now)
                .map_or(now, |node| node.start.max(now));
            let scheduled = (self.next - start).max(0.0);
            (scheduled * f64::from(RATE)).round() as usize + self.pending.len() / 2
        }

        pub(super) fn push(&mut self, pcm: &[i16]) -> Result<(), String> {
            if self.queued() + pcm.len() / 2 > MAX_FRAMES {
                return Err("Nano audio queue overflow".into());
            }
            self.finished = false;
            self.pending.extend_from_slice(pcm);
            self.service()
        }

        pub(super) fn finish(&mut self) -> Result<(), String> {
            self.finished = true;
            self.service()
        }

        pub(super) fn service(&mut self) -> Result<(), String> {
            self.schedule().map_err(error_message)
        }

        fn schedule(&mut self) -> Result<(), JsValue> {
            if self.context.state() == AudioContextState::Closed {
                return Err("Web Audio context closed".into());
            }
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
            let frames = self.pending.len() / 2;
            if frames == 0 {
                return Ok(());
            }
            let remaining = self.next - now;
            if !self.finished {
                // Start with enough contiguous PCM to tolerate a delayed UI
                // or timer callback. Flush short batches near the playback
                // cursor so batching itself cannot starve the queue.
                let minimum = if remaining <= 0.0 {
                    PREFILL_FRAMES
                } else if remaining <= LEAD {
                    1
                } else {
                    BATCH_FRAMES
                };
                if frames < minimum {
                    return Ok(());
                }
            }
            let buffer = self.context.create_buffer(2, frames as u32, RATE as f32)?;
            let mut channel = Vec::with_capacity(frames);
            let pcm = &self.pending;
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
            let now = self.context.current_time();
            let when = if self.next <= now {
                now + LEAD
            } else {
                self.next
            };
            if let Err(error) = source.start_with_when(when) {
                let _ = source.disconnect();
                return Err(error);
            }
            self.pending.clear();
            self.next = when + buffer.duration();
            self.nodes.push(Scheduled {
                source: source.into(),
                start: when,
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
        pub(super) fn open() -> Result<Self, String> {
            Err("Nano audio is unavailable on this target".into())
        }

        pub(super) fn push(&mut self, _: &[i16]) -> Result<(), String> {
            Ok(())
        }

        pub(super) fn queued(&self) -> usize {
            0
        }

        pub(super) fn service(&mut self) -> Result<(), String> {
            Ok(())
        }

        pub(super) fn finish(&mut self) -> Result<(), String> {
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
        let output = sound.resampler.push(rate_hz, pcm);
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
    fn eof_finishes_the_fractional_final_frame() {
        let mut resampler = Resampler::default();
        let input = frames(441, |index| [index as i16, -(index as i16)]);
        let mut pcm = resampler.push(44_100, &input);
        assert_eq!(pcm.len() / 2, 479);
        pcm.extend(resampler.finish());
        assert_eq!(pcm.len() / 2, 480);
        assert_eq!(&pcm[958..], &[440, -440]);
        assert!(resampler.finish().is_empty());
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
    fn resampler_keeps_large_pushes_without_dropping_frames() {
        let source = frames(MAX_FRAMES * 3, |index| {
            let sample = index as i16;
            [sample, sample.wrapping_neg()]
        });
        let mut sound = NanoSound::default();
        let output = resample(&mut sound, 48_000, &source);
        assert_eq!(output.len(), MAX_FRAMES * 3);
        for (offset, frame) in output.iter().enumerate() {
            let sample = offset as i16;
            assert_eq!(*frame, [sample, sample.wrapping_neg()]);
        }
        assert!(sound.resampler.pending.len() <= 2);
    }
}
