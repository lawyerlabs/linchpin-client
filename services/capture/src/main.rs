//! `capture`: Capture local host — loopback axum service + PWA assets.
//!
//! Usage: `capture --data-dir DIR [--port 8765]` — binds 127.0.0.1 only.

use capture::{AppState, Store, router};
use linchpin_stt::candle_whisper::CandleTranscriber;
use std::{path::PathBuf, process::ExitCode, sync::Arc};

fn main() -> ExitCode {
    let mut data_dir: Option<PathBuf> = None;
    let mut port: u16 = 8765;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--data-dir" => data_dir = args.next().map(PathBuf::from),
            "--port" => port = args.next().and_then(|v| v.parse().ok()).unwrap_or(8765),
            _ => {
                eprintln!("usage: capture --data-dir DIR [--port 8765]");
                return ExitCode::from(2);
            }
        }
    }
    let Some(data_dir) = data_dir else {
        eprintln!("usage: capture --data-dir DIR [--port 8765]");
        return ExitCode::from(2);
    };
    let store = match Store::open(&data_dir.join("capture.sqlite"), &data_dir.join("audio")) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("capture: {e}");
            return ExitCode::from(1);
        }
    };
    // Pure-Rust candle backend (linchpin-stt); model dir via CAPTURE_CANDLE_DIR
    // (config.json, tokenizer.json, model.safetensors from openai/whisper-*).
    let model_dir = std::env::var("CAPTURE_CANDLE_DIR").unwrap_or_else(|_| "models/whisper-tiny".into());
    let state = AppState { store, stt: Arc::new(CandleTranscriber::new(model_dir.into())) };
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.expect("bind 127.0.0.1");
        axum::serve(listener, router(state)).await.expect("serve");
    });
    ExitCode::SUCCESS
}
