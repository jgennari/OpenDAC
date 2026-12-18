use crate::library;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, HtmlCanvasElement};
use winit::{
    dpi::{LogicalSize, PhysicalSize},
    platform::web::{WindowAttributesExtWebSys, WindowExtWebSys},
    window::{Window, WindowAttributes},
};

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

pub(super) fn show_live_status(status: Option<&str>) {
    if let Some(element) = document().get_element_by_id("live-status") {
        let status = status.unwrap_or_default();
        if element.text_content().as_deref() != Some(status) {
            element.set_text_content(Some(status));
        }
    }
}

#[wasm_bindgen]
pub fn pick_music_folder() -> Result<(), JsValue> {
    library::web_pick().map_err(|error| JsValue::from_str(&error))
}
