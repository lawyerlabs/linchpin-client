//! Dedicated-worker entry points. The worker owns the parsed-document LRU so
//! parsing and rasterization never run on the page's main thread.

use crate::render::{PageCache, RenderError};
use js_sys::{Object, Reflect, Uint8Array};
use std::{cell::RefCell, sync::Arc};
use wasm_bindgen::prelude::*;

thread_local! {
    static CACHE: RefCell<Option<PageCache>> = const { RefCell::new(None) };
}

fn response(ok: bool, error: Option<RenderError>) -> Object {
    let value = Object::new();
    let _ = Reflect::set(&value, &JsValue::from_str("ok"), &JsValue::from_bool(ok));
    if let Some(error) = error {
        let _ = Reflect::set(
            &value,
            &JsValue::from_str("error"),
            &JsValue::from_str(match error {
                RenderError::Encrypted => "Encrypted",
                RenderError::UnsupportedForm => "UnsupportedForm",
                RenderError::Unreadable => "Unreadable",
                RenderError::TooLarge => "TooLarge",
                RenderError::NoPages => "NoPages",
                RenderError::InvalidPage => "InvalidPage",
                RenderError::PageOutOfRange => "PageOutOfRange",
                RenderError::PageTooLarge => "PageTooLarge",
                RenderError::Backend => "Backend",
            }),
        );
    }
    value
}

#[wasm_bindgen]
pub fn worker_open(bytes: Uint8Array, max_bytes: u32) -> JsValue {
    match PageCache::open(Arc::new(bytes.to_vec()), max_bytes as usize) {
        Ok(cache) => {
            let value = response(true, None);
            let _ = Reflect::set(&value, &JsValue::from_str("page_count"), &JsValue::from_f64(cache.page_count as f64));
            if let Some(has_form) = cache.has_interactive_form() {
                let _ = Reflect::set(&value, &JsValue::from_str("has_interactive_form"), &JsValue::from_bool(has_form));
            }
            CACHE.with(|slot| *slot.borrow_mut() = Some(cache));
            value.into()
        }
        Err(error) => response(false, Some(error)).into(),
    }
}

#[wasm_bindgen]
pub fn worker_render(index: u32, width_px: u32) -> JsValue {
    let result =
        CACHE.with(|slot| slot.borrow_mut().as_mut().ok_or(RenderError::Unreadable).and_then(|cache| cache.render(index as usize, width_px)));
    match result {
        Ok(page) => {
            let value = response(true, None);
            for (name, number) in [
                ("width", page.width as f64),
                ("height", page.height as f64),
                ("width_pt", page.width_pt as f64),
                ("height_pt", page.height_pt as f64),
            ] {
                let _ = Reflect::set(&value, &JsValue::from_str(name), &JsValue::from_f64(number));
            }
            let pixels = Uint8Array::from(page.rgba.as_slice());
            let _ = Reflect::set(&value, &JsValue::from_str("pixels"), &pixels);
            value.into()
        }
        Err(error) => response(false, Some(error)).into(),
    }
}
