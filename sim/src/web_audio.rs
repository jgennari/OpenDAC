//! Web Audio playback on the window thread.
use crate::stream::{FRAMES, Stream};
use echolab::{SAMPLE_RATE, signal::Signal};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AudioBuffer, AudioContext, AudioContextOptions, AudioContextState, AudioScheduledSourceNode,
    GainNode, Window,
};

const LEAD: f64 = 0.015;
const LOOKAHEAD: f64 = 0.060;
const TONE_BLOCKS: usize = 3;
const FADE: f64 = 0.010;

thread_local! {
    static CONTEXT: RefCell<Option<AudioContext>> = const { RefCell::new(None) };
}

fn context() -> Result<AudioContext, JsValue> {
    CONTEXT.with(|context| {
        let mut context = context.borrow_mut();
        if let Some(audio) = &*context
            && audio.state() != AudioContextState::Closed
        {
            return Ok(audio.clone());
        }
        let options = AudioContextOptions::new();
        options.set_sample_rate(SAMPLE_RATE as f32);
        let audio = AudioContext::new_with_context_options(&options)?;
        *context = Some(audio.clone());
        Ok(audio)
    })
}

struct Scheduled {
    source: AudioScheduledSourceNode,
    end: f64,
}

struct Playback {
    context: AudioContext,
    gain: GainNode,
    stream: Stream,
    frequency: u32,
    nodes: Vec<Scheduled>,
    next: f64,
    stopped: bool,
    error: Option<String>,
}

impl Playback {
    fn buffer(&mut self, frames: u32) -> Result<AudioBuffer, JsValue> {
        let buffer = self.context.create_buffer(2, frames, SAMPLE_RATE as f32)?;
        let mut pcm = [[0; 2]; FRAMES];
        let mut channels = [[0.0; 8 * FRAMES]; 2];
        let mut offset = 0;
        while offset < frames {
            let count = (frames - offset).min((8 * FRAMES) as u32) as usize;
            for start in (0..count).step_by(FRAMES) {
                self.stream.render(&mut pcm, self.frequency, false);
                let end = (start + FRAMES).min(count);
                for (i, frame) in (start..end).zip(pcm) {
                    for ch in 0..2 {
                        channels[ch][i] = f32::from(frame[ch]) / 32768.0;
                    }
                }
            }
            for (ch, samples) in channels.iter().enumerate() {
                buffer.copy_to_channel_with_start_in_channel(
                    &samples[..count],
                    ch as i32,
                    offset,
                )?;
            }
            offset += count as u32;
        }
        Ok(buffer)
    }

    fn schedule(&mut self, buffer: AudioBuffer, when: f64) -> Result<(), JsValue> {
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

    fn refill(&mut self) -> Result<(), JsValue> {
        if self.stopped || self.error.is_some() {
            return Ok(());
        }
        let now = self.context.current_time();
        self.nodes.retain(|node| {
            if node.end <= now {
                let _ = node.source.disconnect();
                false
            } else {
                true
            }
        });
        if self.next <= now {
            // Leave time to enqueue fresh audio after timer throttling.
            self.next = now + LEAD;
        }
        while self.next < now + LOOKAHEAD {
            let buffer = self.buffer((TONE_BLOCKS * FRAMES) as u32)?;
            self.schedule(buffer, self.next)?;
        }
        Ok(())
    }
}

struct Timer {
    handle: i32,
    _callback: Closure<dyn FnMut()>,
}

pub struct DesktopSound {
    playback: Rc<RefCell<Playback>>,
    window: Window,
    timer: Option<Timer>,
}

impl DesktopSound {
    #[doc(hidden)]
    pub fn pcm_context() -> Result<AudioContext, JsValue> {
        context()
    }

    pub fn open(signal: Signal) -> Result<Self, String> {
        Self::start(signal).map_err(|error| format!("Cannot open Web Audio: {error:?}"))
    }

    fn start(signal: Signal) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Web Audio requires a browser window")?;
        let stream = Stream::new(signal)?;
        let frequency = stream.frequency();
        let context = context()?;
        let gain = context.create_gain()?;
        let playback = Rc::new(RefCell::new(Playback {
            context: context.clone(),
            gain,
            stream,
            frequency,
            nodes: Vec::new(),
            next: 0.0,
            stopped: false,
            error: None,
        }));
        let mut sound = Self {
            playback,
            window,
            timer: None,
        };

        // Request resume synchronously while the play gesture is active.
        let resume = context.resume()?;
        let weak = Rc::downgrade(&sound.playback);
        spawn_local(async move {
            if let Err(error) = JsFuture::from(resume).await
                && let Some(playback) = weak.upgrade()
            {
                playback.borrow_mut().error = Some(format!("Cannot resume Web Audio: {error:?}"));
            }
        });

        {
            let mut playback = sound.playback.borrow_mut();
            playback
                .gain
                .connect_with_audio_node(&context.destination())?;
            if frequency == 0 {
                // A single scheduled buffer keeps the bench sequence and other
                // finite sounds continuous even if the window timer is delayed.
                let buffer = playback.buffer(signal.frames())?;
                playback.schedule(buffer, context.current_time() + LEAD)?;
            } else {
                playback.refill()?;
            }
        }
        if frequency != 0 {
            let weak = Rc::downgrade(&sound.playback);
            let callback = Closure::<dyn FnMut()>::new(move || {
                if let Some(playback) = weak.upgrade() {
                    let mut playback = playback.borrow_mut();
                    if let Err(error) = playback.refill() {
                        playback.error = Some(format!("Cannot schedule Web Audio: {error:?}"));
                    }
                }
            });
            let handle = sound
                .window
                .set_interval_with_callback_and_timeout_and_arguments_0(
                    callback.as_ref().unchecked_ref(),
                    20,
                )?;
            sound.timer = Some(Timer {
                handle,
                _callback: callback,
            });
        }
        Ok(sound)
    }

    pub fn set_frequency(&self, hz: u32) {
        self.playback.borrow_mut().frequency = hz;
    }

    pub fn running(&self) -> Result<bool, String> {
        let playback = self.playback.borrow();
        if let Some(error) = &playback.error {
            return Err(error.clone());
        }
        if playback.context.state() == AudioContextState::Closed {
            return Err("Web Audio context closed".into());
        }
        Ok(!playback.stopped
            && (self.timer.is_some() || playback.context.current_time() < playback.next))
    }

    pub fn fade_out(&self) {
        let mut playback = self.playback.borrow_mut();
        if playback.stopped {
            return;
        }
        playback.stopped = true;
        if let Some(timer) = &self.timer {
            self.window.clear_interval_with_handle(timer.handle);
        }
        let now = playback.context.current_time();
        let nodes = std::mem::take(&mut playback.nodes);
        let gain = playback.gain.clone();
        if playback.next <= now || playback.context.state() != AudioContextState::Running {
            let _ = gain.disconnect();
            for node in nodes {
                let _ = node.source.stop();
                let _ = node.source.disconnect();
            }
            return;
        }

        let param = gain.gain();
        let _ = param.set_value_at_time(1.0, now);
        let _ = param.linear_ramp_to_value_at_time(0.0, now + FADE);
        for node in nodes {
            let _ = node.source.stop_with_when(now + FADE);
        }
        let cleanup = Closure::once_into_js({
            let gain = gain.clone();
            move || {
                let _ = gain.disconnect();
            }
        });
        if self
            .window
            .set_timeout_with_callback_and_timeout_and_arguments_0(cleanup.unchecked_ref(), 50)
            .is_err()
        {
            let _ = gain.disconnect();
            let _ = cleanup
                .unchecked_into::<js_sys::Function>()
                .call0(&JsValue::UNDEFINED);
        }
    }
}

impl Drop for DesktopSound {
    fn drop(&mut self) {
        self.fade_out();
    }
}
