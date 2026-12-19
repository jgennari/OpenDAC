use super::{MusicOutput, scan};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{HtmlAudioElement, Url};

#[derive(Default)]
struct Playback {
    pending: Cell<bool>,
    failure: RefCell<Option<String>>,
}

pub struct DesktopOutput {
    audio: HtmlAudioElement,
    url: String,
    playback: Rc<Playback>,
}

impl DesktopOutput {
    fn play(&mut self) -> Result<(), String> {
        let promise = self.audio.play().map_err(describe)?;
        // A rejected play from before a pause or stop must not fail the new attempt.
        self.playback = Rc::new(Playback {
            pending: Cell::new(true),
            failure: RefCell::default(),
        });
        let attempt = Rc::downgrade(&self.playback);
        spawn_local(async move {
            let result = JsFuture::from(promise).await;
            if let Some(attempt) = attempt.upgrade() {
                attempt.pending.set(false);
                if let Err(error) = result {
                    *attempt.failure.borrow_mut() = Some(describe(error));
                }
            }
        });
        Ok(())
    }
}

impl MusicOutput for DesktopOutput {
    fn open(path: &Path, volume: u8) -> Result<Self, String> {
        let file = scan::file(path).ok_or_else(|| "Track unavailable".to_owned())?;
        let audio = HtmlAudioElement::new().map_err(describe)?;
        let url = Url::create_object_url_with_blob(&file).map_err(describe)?;
        audio.set_src(&url);
        let mut output = Self {
            audio,
            url,
            playback: Rc::default(),
        };
        output.set_volume(volume);
        output.play()?;
        Ok(output)
    }

    fn pause(&mut self) -> Result<bool, String> {
        self.service()?;
        if self.audio.ended() {
            return Ok(false);
        }
        self.audio.pause().map_err(describe)?;
        self.playback = Rc::default();
        Ok(true)
    }

    fn resume(&mut self) -> Result<(), String> {
        self.play()
    }

    fn running(&self) -> Result<bool, String> {
        Ok(self.playback.pending.get() || (!self.audio.paused() && !self.audio.ended()))
    }

    fn service(&mut self) -> Result<(), String> {
        if let Some(error) = self.playback.failure.borrow_mut().take() {
            return Err(error);
        }
        if let Some(error) = self.audio.error() {
            let message = error.message();
            return Err(if message.is_empty() {
                format!("Browser media error {}", error.code())
            } else {
                message
            });
        }
        Ok(())
    }

    fn progress(&self) -> Option<(u32, u32)> {
        echolab_sim::media_progress(self.audio.current_time(), self.audio.duration())
    }

    fn set_volume(&mut self, volume: u8) {
        self.audio.set_volume(f64::from(volume.min(100)) / 100.0);
    }
}

impl Drop for DesktopOutput {
    fn drop(&mut self) {
        let _ = self.audio.pause();
        let _ = self.audio.remove_attribute("src");
        self.audio.load();
        let _ = Url::revoke_object_url(&self.url);
    }
}

fn describe(value: JsValue) -> String {
    if let Some(error) = value.dyn_ref::<js_sys::Error>() {
        return error.message().into();
    }
    js_sys::Reflect::get(&value, &JsValue::from_str("message"))
        .ok()
        .and_then(|message| message.as_string())
        .or_else(|| value.as_string())
        .unwrap_or_else(|| "Browser audio error".into())
}
