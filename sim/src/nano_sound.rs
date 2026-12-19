//! Host playback of the virtual Nano's interleaved stereo PCM.

const RATE: u32 = echolab::SAMPLE_RATE;
const MAX_FRAMES: usize = RATE as usize / 10;
const ATTENUATION: i16 = 4;

#[derive(Default)]
pub struct NanoSound {
    output: Option<backend::Output>,
}

impl NanoSound {
    pub fn push(&mut self, pcm: Vec<i16>) -> Result<(), String> {
        if pcm.is_empty() {
            return Ok(());
        }
        if !pcm.len().is_multiple_of(2) {
            return Err("Nano audio needs complete stereo frames".into());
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
    }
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
#[test]
fn empty_and_incomplete_input_leave_output_closed() {
    let mut sound = NanoSound::default();
    assert!(sound.push(Vec::new()).is_ok());
    assert!(sound.push(vec![1]).is_err());
    sound.stop();
    assert!(sound.output.is_none());
}
