//! Browser audio context for Nano PCM playback.
use opendac::SAMPLE_RATE;
use std::cell::RefCell;
use wasm_bindgen::JsValue;
use web_sys::{AudioContext, AudioContextOptions, AudioContextState};

pub struct DesktopSound;

impl DesktopSound {
    #[doc(hidden)]
    pub fn pcm_context() -> Result<AudioContext, JsValue> {
        thread_local! {
            static CONTEXT: RefCell<Option<AudioContext>> = const { RefCell::new(None) };
        }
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
}
