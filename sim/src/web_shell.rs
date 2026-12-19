use crate::{firmware_ui::Media, library};
use echolab_sim::nano;
use js_sys::{Array, Uint8Array};
use std::cell::RefCell;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, HtmlCanvasElement};
use winit::{
    dpi::{LogicalSize, PhysicalSize},
    event_loop::EventLoopProxy,
    platform::web::{WindowAttributesExtWebSys, WindowExtWebSys},
    window::{Window, WindowAttributes},
};

pub(super) enum AppEvent {
    Register(String, Vec<u8>),
    Select(usize),
    Mount(Media),
    Simulator,
}

thread_local! {
    static APP: RefCell<Option<EventLoopProxy<AppEvent>>> = const { RefCell::new(None) };
}

pub(super) fn install(proxy: EventLoopProxy<AppEvent>) {
    APP.with(|app| app.replace(Some(proxy)));
}

fn send(event: AppEvent) -> Result<(), JsValue> {
    APP.with(|app| {
        app.borrow()
            .as_ref()
            .ok_or_else(|| JsValue::from_str("The simulator has not started"))?
            .send_event(event)
            .map_err(|_| JsValue::from_str("The simulator has closed"))
    })
}

fn document() -> Document {
    web_sys::window()
        .and_then(|window| window.document())
        .expect("OpenDAC browser document")
}

pub(super) fn window_attributes() -> WindowAttributes {
    let canvas = document()
        .get_element_by_id("echolab")
        .and_then(|element| element.dyn_into::<HtmlCanvasElement>().ok())
        .expect("OpenDAC canvas");
    Window::default_attributes()
        // Focusing the canvas during startup scrolls the header offscreen in Safari.
        // Let the visitor focus it by pointer, keyboard or the simulator link.
        .with_active(false)
        .with_canvas(Some(canvas))
        .with_prevent_default(false)
}

pub(super) fn canvas_size(window: &Window) -> PhysicalSize<u32> {
    let canvas = window.canvas().expect("OpenDAC canvas");
    // winit scales DOM pointer positions using devicePixelRatio. Derive the
    // backing size the same way when a browser reports an unscaled content box.
    LogicalSize::new(canvas.client_width(), canvas.client_height())
        .to_physical(window.scale_factor())
}

fn show_text(document: &Document, id: &str, text: &str) {
    if let Some(element) = document.get_element_by_id(id)
        && element.text_content().as_deref() != Some(text)
    {
        element.set_text_content(Some(text));
    }
}

pub(super) fn show_status(live: Option<&str>, nano: Option<&str>, nano_index: Option<usize>) {
    let document = document();
    for (id, status) in [("live-status", live), ("nano-status", nano)] {
        show_text(&document, id, status.unwrap_or_default());
    }
    if let Some(canvas) = document.get_element_by_id("echolab") {
        let mode = if let Some(index) = nano_index {
            let index = index.to_string();
            if canvas.get_attribute("data-nano-index").as_deref() != Some(&index) {
                let _ = canvas.set_attribute("data-nano-index", &index);
            }
            "nano"
        } else {
            if canvas.has_attribute("data-nano-index") {
                let _ = canvas.remove_attribute("data-nano-index");
            }
            if live.is_some() { "live" } else { "simulator" }
        };
        if canvas.get_attribute("data-mode").as_deref() != Some(mode) {
            let _ = canvas.set_attribute("data-mode", mode);
        }
    }
}

pub(super) fn show_sd_result(count: usize, result: Result<(), String>) {
    let document = document();
    if let Some(canvas) = document.get_element_by_id("echolab") {
        let count = count.to_string();
        if canvas.get_attribute("data-nano-sd-count").as_deref() != Some(&count) {
            let _ = canvas.set_attribute("data-nano-sd-count", &count);
        }
    }
    match result {
        Ok(()) => {
            let status = match count {
                0 => "Virtual SD cleared.".to_owned(),
                1 => "1 audio file on the virtual SD.".to_owned(),
                _ => format!("{count} audio files on the virtual SD."),
            };
            show_text(&document, "nano-sd-status", &status);
            show_text(&document, "nano-sd-error", "");
        }
        Err(error) => show_text(&document, "nano-sd-error", &error),
    }
}

#[wasm_bindgen]
pub fn pick_music_folder() -> Result<(), JsValue> {
    library::web_pick().map_err(|error| JsValue::from_str(&error))
}

#[wasm_bindgen]
pub fn load_nano_firmware(name: String, bytes: Uint8Array) -> Result<(), JsValue> {
    let bytes = bytes.to_vec();
    nano::validate(&bytes).map_err(|error| JsValue::from_str(&error))?;
    send(AppEvent::Register(name, bytes))
}

#[wasm_bindgen]
pub fn select_nano_firmware(index: usize) -> Result<(), JsValue> {
    send(AppEvent::Select(index))
}

#[wasm_bindgen]
pub fn mount_nano_sd(names: Array, data: Array) -> Result<(), JsValue> {
    if names.length() != data.length() {
        return Err(JsValue::from_str(
            "Each virtual SD file needs a name and bytes",
        ));
    }
    let media: Result<Media, JsValue> = names
        .iter()
        .zip(data.iter())
        .map(|(name, bytes)| {
            let name = name
                .as_string()
                .ok_or_else(|| JsValue::from_str("Expected a filename"))?;
            let bytes = bytes
                .dyn_into::<Uint8Array>()
                .map_err(|_| JsValue::from_str("Expected virtual SD file bytes"))?;
            Ok((name, bytes.to_vec()))
        })
        .collect();
    send(AppEvent::Mount(media?))
}

#[wasm_bindgen]
pub fn return_to_simulator() -> Result<(), JsValue> {
    send(AppEvent::Simulator)
}
