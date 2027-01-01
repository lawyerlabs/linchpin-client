//! The page's side of the worker. `module-boot.js` puts the functions of `page-worker-client.js` in the global
//! `signWorker` or `convertWorker`, because both modules can be in one tab.

use crate::render::{Page, RenderError};
use js_sys::{Reflect, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen::{Clamped, JsCast};
use wasm_bindgen_futures::JsFuture;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, ImageData};

#[wasm_bindgen]
extern "C" {
    type Functions;
    #[wasm_bindgen(method, catch, js_name = open)]
    fn open_request(this: &Functions, bytes: &Uint8Array, max_bytes: u32) -> Result<js_sys::Promise, JsValue>;
    #[wasm_bindgen(method, catch, js_name = render)]
    fn render_request(this: &Functions, index: u32, width_px: u32) -> Result<js_sys::Promise, JsValue>;
    #[wasm_bindgen(method, catch, js_name = reset)]
    fn reset_request(this: &Functions) -> Result<(), JsValue>;
}

/// One module's worker. It holds at most one open document.
pub struct Worker(&'static str);

impl Worker {
    /// `global` is the name that `module-boot.js` gave to the functions.
    pub const fn named(global: &'static str) -> Self {
        Self(global)
    }

    fn functions(&self) -> Result<Functions, RenderError> {
        let found = Reflect::get(&js_sys::global(), &JsValue::from_str(self.0)).map_err(|_| RenderError::Backend)?;
        if found.is_object() { Ok(found.unchecked_into()) } else { Err(RenderError::Backend) }
    }

    /// Opens a document of at most `max_bytes` in place of the last one, and returns its number of pages. The
    /// browser moves the memory of `bytes` to the worker, so give it a copy.
    pub async fn open(&self, bytes: Uint8Array, max_bytes: u32) -> Result<usize, RenderError> {
        let value = answer(self.functions()?.open_request(&bytes, max_bytes)).await?;
        page_count(&value)
    }

    /// Sign must not pass a PDF with interactive form fields to a provider that can strip them.
    pub async fn open_for_sign(&self, bytes: Uint8Array, max_bytes: u32) -> Result<usize, RenderError> {
        let value = answer(self.functions()?.open_request(&bytes, max_bytes)).await?;
        match Reflect::get(&value, &JsValue::from_str("has_interactive_form")).ok().and_then(|v| v.as_bool()) {
            Some(false) => page_count(&value),
            Some(true) => Err(RenderError::UnsupportedForm),
            None => Err(RenderError::Unreadable),
        }
    }

    /// Draws page `index`, from 0, at `width_px` device pixels.
    pub async fn render(&self, index: usize, width_px: u32) -> Result<Page, RenderError> {
        let index = u32::try_from(index).map_err(|_| RenderError::PageOutOfRange)?;
        let value = answer(self.functions()?.render_request(index, width_px)).await?;
        let rgba =
            Reflect::get(&value, &JsValue::from_str("pixels")).map(|value| Uint8Array::new(&value).to_vec()).map_err(|_| RenderError::Backend)?;
        let (width, height) = (number(&value, "width")?, number(&value, "height")?);
        let whole = |side: f64| side >= 1.0 && side <= f64::from(u32::MAX);
        if !whole(width) || !whole(height) || rgba.len() != width as usize * height as usize * 4 {
            return Err(RenderError::Backend);
        }
        let (width_pt, height_pt) = (number(&value, "width_pt")? as f32, number(&value, "height_pt")? as f32);
        Ok(Page { width: width as u32, height: height as u32, rgba, width_pt, height_pt })
    }

    /// Ends the worker, which frees the document. Requests that are open fail.
    pub fn reset(&self) {
        if let Ok(functions) = self.functions() {
            let _ = functions.reset_request();
        }
    }
}

async fn answer(request: Result<js_sys::Promise, JsValue>) -> Result<JsValue, RenderError> {
    let promise = request.map_err(|_| RenderError::Backend)?;
    let value = JsFuture::from(promise).await.map_err(|_| RenderError::Backend)?;
    let get = |name| Reflect::get(&value, &JsValue::from_str(name)).ok();
    if get("ok").and_then(|ok| ok.as_bool()) == Some(true) {
        return Ok(value);
    }
    Err(match get("error").and_then(|error| error.as_string()).as_deref() {
        Some("Encrypted") => RenderError::Encrypted,
        Some("UnsupportedForm") => RenderError::UnsupportedForm,
        Some("TooLarge") => RenderError::TooLarge,
        Some("NoPages") => RenderError::NoPages,
        Some("InvalidPage") => RenderError::InvalidPage,
        Some("PageOutOfRange") => RenderError::PageOutOfRange,
        Some("PageTooLarge") => RenderError::PageTooLarge,
        Some("Backend") => RenderError::Backend,
        _ => RenderError::Unreadable,
    })
}

fn page_count(value: &JsValue) -> Result<usize, RenderError> {
    let pages = number(value, "page_count")?;
    if pages >= 1.0 && pages <= f64::from(u32::MAX) { Ok(pages as usize) } else { Err(RenderError::Backend) }
}

fn number(value: &JsValue, name: &str) -> Result<f64, RenderError> {
    Reflect::get(value, &JsValue::from_str(name)).ok().and_then(|value| value.as_f64()).ok_or(RenderError::Backend)
}

/// Shows a drawn page. The canvas gets the size of the page in device pixels.
pub fn paint(canvas: &HtmlCanvasElement, page: &Page) -> Result<(), JsValue> {
    canvas.set_width(page.width);
    canvas.set_height(page.height);
    let context: CanvasRenderingContext2d = canvas.get_context("2d")?.ok_or(JsValue::NULL)?.dyn_into()?;
    let data = ImageData::new_with_u8_clamped_array_and_sh(Clamped(&page.rgba), page.width, page.height)?;
    context.put_image_data(&data, 0.0, 0.0)
}
