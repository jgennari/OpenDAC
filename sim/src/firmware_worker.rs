//! Nano execution in a dedicated worker, with WebAudio on the window thread.

use super::*;
use js_sys::{Array, Int16Array, Uint8Array};
use opendac::SAMPLE_RATE;
use opendac_sim::nano::HostAudio;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use web_sys::{
    DedicatedWorkerGlobalScope, ErrorEvent, MessageEvent, Window, Worker, WorkerOptions,
};

const CREDIT_INTERVAL_MS: i32 = 8;
// Count in-flight batches against the same 250 ms sink cap. Allow one
// final 4 ms guest quantum and rounding at a sample-rate transition.
const RESERVE: usize = SAMPLE_RATE as usize * 240 / 1000;
const _: () = assert!(RESERVE + SAMPLE_RATE as usize / 200 < crate::nano_sound::MAX_FRAMES);

fn message(tag: &str, fields: impl IntoIterator<Item = JsValue>) -> Array {
    std::iter::once(JsValue::from_str(tag))
        .chain(fields)
        .collect()
}

fn number(message: &Array, index: u32) -> f64 {
    message.get(index).as_f64().expect("numeric worker field")
}

fn js_error(error: JsValue) -> String {
    error.as_string().unwrap_or_else(|| format!("{error:?}"))
}

struct WindowAudio {
    snapshot: Snapshot,
    sound: NanoSound,
    generation: u32,
    enabled: bool,
    received: f64,
    last_credit: Option<(f64, usize)>,
}

impl WindowAudio {
    fn credit(&mut self, worker: &Worker) -> Result<(), String> {
        let credit = (self.received, self.sound.queued());
        if self.enabled && self.last_credit != Some(credit) {
            worker
                .post_message(&message(
                    "credit",
                    [
                        self.generation.into(),
                        credit.0.into(),
                        (credit.1 as u32).into(),
                    ],
                ))
                .map_err(js_error)?;
            self.last_credit = Some(credit);
        }
        Ok(())
    }

    fn mute(&mut self, worker: &Worker) {
        self.sound.stop();
        self.enabled = false;
        self.generation = self.generation.wrapping_add(1);
        self.received = 0.0;
        self.last_credit = None;
        if let Err(error) = worker.post_message(&message("mute", [self.generation.into()])) {
            self.halt(js_error(error));
        }
    }

    fn halt(&mut self, error: String) {
        self.sound.stop();
        self.enabled = false;
        self.snapshot.halted = true;
        self.snapshot.error = Some(error);
    }

    fn audio_result(&mut self, worker: &Worker, result: Result<(), String>) {
        if let Err(error) = result {
            self.mute(worker);
            self.snapshot.error = Some(format!("Audio muted: {error}"));
        }
    }

    fn receive(&mut self, worker: &Worker, data: Array) {
        match data.get(0).as_string().as_deref() {
            Some("halted") => self.snapshot.halted = true,
            Some("frame") => Uint8Array::from(data.get(1)).copy_to(&mut self.snapshot.pixels),
            Some("error") => {
                let error = js_error(data.get(1));
                if data.get(2).as_bool().unwrap_or(true) {
                    self.halt(error);
                } else {
                    self.mute(worker);
                    self.snapshot.error = Some(error);
                }
            }
            Some("pcm" | "eof" | "stop")
                if self.enabled && number(&data, 1) as u32 == self.generation =>
            {
                let result = self.receive_audio(worker, &data);
                self.audio_result(worker, result);
            }
            _ => {}
        }
    }

    fn receive_audio(&mut self, worker: &Worker, data: &Array) -> Result<(), String> {
        match data.get(0).as_string().as_deref() {
            Some("pcm") => {
                for chunk in Array::from(&data.get(3)).iter() {
                    let chunk = Array::from(&chunk);
                    self.sound.push_at(
                        number(&chunk, 0) as u32,
                        Int16Array::from(chunk.get(1)).to_vec(),
                    )?;
                }
                self.received = number(data, 2);
            }
            Some("eof") => self.sound.finish()?,
            Some("stop") => self.sound.stop(),
            _ => unreachable!(),
        }
        self.credit(worker)
    }
}

pub(super) struct Runner {
    state: Rc<RefCell<WindowAudio>>,
    worker: Worker,
    window: Window,
    timer: i32,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _error: Closure<dyn FnMut(ErrorEvent)>,
    _timer: Closure<dyn FnMut()>,
}

impl Runner {
    pub(super) fn start(image: &[u8], media: &Media) -> Result<Self, String> {
        Self::spawn(image, media)
            .map_err(|error| format!("Cannot start Virtual Nano worker: {}", js_error(error)))
    }

    fn spawn(image: &[u8], media: &Media) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Virtual Nano requires a browser window")?;
        let options = WorkerOptions::new();
        options.set_type(web_sys::WorkerType::Module);
        let worker = Worker::new_with_options("./nano-worker.js", &options)?;
        let state = Rc::new(RefCell::new(WindowAudio {
            snapshot: Snapshot::new([0; 512]),
            sound: NanoSound::default(),
            generation: 0,
            enabled: false,
            received: 0.0,
            last_credit: None,
        }));
        let output = state.clone();
        let destination = worker.clone();
        let on_message = Closure::new(move |event: MessageEvent| {
            output
                .borrow_mut()
                .receive(&destination, Array::from(&event.data()));
        });
        let output = state.clone();
        let on_error = Closure::new(move |event: ErrorEvent| {
            event.prevent_default();
            output
                .borrow_mut()
                .halt(format!("Virtual Nano worker: {}", event.message()));
        });
        let output = state.clone();
        let destination = worker.clone();
        let pump = Closure::<dyn FnMut()>::new(move || {
            let mut state = output.borrow_mut();
            let result = state
                .sound
                .service()
                .and_then(|()| state.credit(&destination));
            state.audio_result(&destination, result);
        });
        let timer = match window.set_interval_with_callback_and_timeout_and_arguments_0(
            pump.as_ref().unchecked_ref(),
            CREDIT_INTERVAL_MS,
        ) {
            Ok(timer) => timer,
            Err(error) => {
                worker.terminate();
                return Err(error);
            }
        };
        worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        let runner = Self {
            state,
            worker,
            window,
            timer,
            _message: on_message,
            _error: on_error,
            _timer: pump,
        };
        let rx = Uint8Array::from(image);
        let transfer = Array::of1(&rx.buffer());
        let files: Array = media
            .iter()
            .map(|(name, bytes)| {
                let bytes = Uint8Array::from(bytes.as_slice());
                transfer.push(&bytes.buffer());
                Array::of2(&name.as_str().into(), &bytes)
            })
            .collect();
        runner
            .worker
            .post_message_with_transfer(&message("boot", [rx.into(), files.into()]), &transfer)?;
        Ok(runner)
    }

    pub(super) fn input(&mut self, event: VirtualInput) {
        let mut state = self.state.borrow_mut();
        let (kind, steps) = match event {
            VirtualInput::Cancel => ("cancel", 0),
            VirtualInput::Loader(down) => ("loader", i32::from(down)),
            VirtualInput::Button(event) => match event {
                Event::Play => {
                    if let Err(error) = state.sound.prepare() {
                        state.audio_result(&self.worker, Err(error));
                        return;
                    }
                    state.enabled = true;
                    ("play", 0)
                }
                Event::Rotate(steps) => ("rotate", steps),
                Event::Select => ("select", 0),
                Event::Back => ("back", 0),
                Event::Previous => ("previous", 0),
                Event::Next => ("next", 0),
                Event::WheelPress => ("wheel-press", 0),
                Event::WheelRelease => ("wheel-release", 0),
                _ => return,
            },
        };
        if let Err(error) = self.worker.post_message(&message(
            "input",
            [state.generation.into(), kind.into(), steps.into()],
        )) {
            state.halt(js_error(error));
        }
    }

    pub(super) fn mute(&mut self) {
        self.state.borrow_mut().mute(&self.worker);
    }

    pub(super) fn read(&self) -> ([u8; 512], Option<String>, bool) {
        let snapshot = &mut self.state.borrow_mut().snapshot;
        (snapshot.pixels, snapshot.error.take(), snapshot.halted)
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.window.clear_interval_with_handle(self.timer);
        self.worker.set_onmessage(None);
        self.worker.set_onerror(None);
        self.worker.terminate();
        self.state.borrow_mut().sound.stop();
    }
}

struct WorkerAudio {
    scope: DedicatedWorkerGlobalScope,
    generation: u32,
    sent: f64,
    received: f64,
    reserve: usize,
    batch: Vec<HostAudio>,
    batch_frames: f64,
}

impl WorkerAudio {
    fn reset(&mut self, generation: u32) {
        self.generation = generation;
        self.sent = 0.0;
        self.received = 0.0;
        self.reserve = 0;
        self.batch.clear();
        self.batch_frames = 0.0;
    }

    fn signal(&self, tag: &str) -> Result<(), String> {
        self.scope
            .post_message(&message(tag, [self.generation.into()]))
            .map_err(js_error)
    }

    fn flush(&mut self) -> Result<(), String> {
        if self.batch.is_empty() {
            return Ok(());
        }
        self.sent += std::mem::take(&mut self.batch_frames);
        let transfer = Array::new();
        let chunks: Array = self
            .batch
            .drain(..)
            .map(|chunk| {
                let pcm = Int16Array::from(chunk.pcm.as_slice());
                transfer.push(&pcm.buffer());
                Array::of2(&chunk.rate_hz.into(), &pcm)
            })
            .collect();
        self.scope
            .post_message_with_transfer(
                &message(
                    "pcm",
                    [self.generation.into(), self.sent.into(), chunks.into()],
                ),
                &transfer,
            )
            .map_err(js_error)
    }
}

impl AudioSink for WorkerAudio {
    const QUEUE_TARGET: usize = RESERVE;

    fn push_at(&mut self, rate_hz: u32, pcm: Vec<i16>) -> Result<(), String> {
        self.batch_frames += (pcm.len() / 2) as f64 * f64::from(SAMPLE_RATE) / f64::from(rate_hz);
        if let Some(chunk) = self
            .batch
            .last_mut()
            .filter(|chunk| chunk.rate_hz == rate_hz)
        {
            chunk.pcm.extend(pcm);
        } else {
            self.batch.push(HostAudio { rate_hz, pcm });
        }
        Ok(())
    }

    fn queued(&self) -> usize {
        // Count frames in transit as well as those queued by WebAudio. An old
        // report overestimates reserve until the window can send fresh credit.
        self.reserve
            + (self.sent - self.received + self.batch_frames)
                .max(0.0)
                .ceil() as usize
    }

    fn service(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn finish(&mut self) -> Result<(), String> {
        self.flush()?;
        self.signal("eof")
    }

    fn stop(&mut self) {
        self.batch.clear();
        self.batch_frames = 0.0;
        let _ = self.signal("stop");
    }
}

/// Runs inside nano-worker.js. The window owns the AudioContext and publishes
/// playback credit, while this instance owns all emulated CPU and peripherals.
#[wasm_bindgen]
pub struct NanoWorker {
    engine: Engine<WorkerAudio>,
    snapshot: Snapshot,
}

#[wasm_bindgen]
impl NanoWorker {
    #[wasm_bindgen(constructor)]
    pub fn new(image: Uint8Array, files: Array) -> Result<NanoWorker, JsValue> {
        let media = files
            .iter()
            .map(|file| {
                let file = Array::from(&file);
                let name = file.get(0).as_string().ok_or("Expected a filename")?;
                Ok((name, Uint8Array::from(file.get(1)).to_vec()))
            })
            .collect::<Result<Media, JsValue>>()?;
        let nano = load_nano(&image.to_vec(), media).map_err(|error| JsValue::from_str(&error))?;
        let snapshot = Snapshot::new([0; 512]);
        let scope = js_sys::global().unchecked_into();
        let audio = WorkerAudio {
            scope,
            generation: 0,
            sent: 0.0,
            received: 0.0,
            reserve: 0,
            batch: Vec::new(),
            batch_frames: 0.0,
        };
        Ok(Self {
            engine: Engine::new(nano, Instant::now(), audio),
            snapshot,
        })
    }

    pub fn command(&mut self, data: Array) {
        let generation = number(&data, 1) as u32;
        match data.get(0).as_string().as_deref() {
            Some("mute") => {
                self.engine.mute();
                self.engine.sound.reset(generation);
            }
            Some("credit") if generation == self.engine.sound.generation => {
                self.engine.sound.received = number(&data, 2);
                self.engine.sound.reserve = number(&data, 3) as usize;
            }
            Some("input") if generation == self.engine.sound.generation => {
                let event = match data.get(2).as_string().as_deref() {
                    Some("cancel") => VirtualInput::Cancel,
                    Some("loader") => VirtualInput::Loader(number(&data, 3) != 0.0),
                    kind => VirtualInput::Button(match kind {
                        Some("play") => Event::Play,
                        Some("rotate") => Event::Rotate(number(&data, 3) as i32),
                        Some("select") => Event::Select,
                        Some("back") => Event::Back,
                        Some("previous") => Event::Previous,
                        Some("next") => Event::Next,
                        Some("wheel-press") => Event::WheelPress,
                        Some("wheel-release") => Event::WheelRelease,
                        _ => return,
                    }),
                };
                self.engine.input(event);
            }
            _ => {}
        }
    }

    /// A zero delay lets the JS message channel schedule another bounded slice.
    /// Returning a positive delay waits for wall time or more playback credit.
    pub fn tick(&mut self) -> Result<i32, JsValue> {
        let before = self.snapshot.pixels;
        let result = self
            .engine
            .pump(Instant::now())
            .and_then(|()| self.engine.sound.flush());
        self.snapshot.update(&mut self.engine, result);
        let sound = &self.engine.sound;
        if self.snapshot.pixels != before {
            let pixels = Uint8Array::from(self.snapshot.pixels.as_slice());
            sound
                .scope
                .post_message(&message("frame", [pixels.into()]))?;
        }
        if let Some(error) = self.snapshot.error.take() {
            sound.scope.post_message(&message(
                "error",
                [error.into(), self.snapshot.halted.into()],
            ))?;
        }
        Ok(if self.snapshot.halted {
            sound.scope.post_message(&message("halted", []))?;
            -1
        } else if self.engine.transition_until.is_some()
            || (self.engine.feeding && sound.queued() < RESERVE)
        {
            0
        } else {
            QUANTUM.as_millis() as i32
        })
    }
}
