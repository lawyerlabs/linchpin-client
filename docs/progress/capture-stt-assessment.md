# Capture STT backend assessment (issue #51/#54)

Tested 2026-12-22 on this machine (CPU only), `jfk.wav` (11 s, 16 kHz
mono), `tiny` model for both backends. Both implemented behind the
`Transcriber` trait in `crates/capture-stt`.

| | whisper-rs 0.16.0 | candle-transformers 0.11 |
|---|---|---|
| Pure Rust | No — whisper.cpp (C++) via `whisper-rs-sys` | Yes — no C/C++ toolchain |
| Build | Requires cmake + C/C++ compiler | `cargo build` only |
| Licence | Unlicense (crate) + MIT (whisper.cpp) + MIT (ggml weights) | MIT OR Apache-2.0 (candle) + Apache-2.0 (OpenAI weights) |
| Result on jfk.wav | Correct transcript ("…fellow Americans ask not…") | Correct transcript |
| Wall time (incl. model load) | ~4.4 s | ~3.2 s |
| Weights | ggml `ggml-tiny.bin` (77 MB) drop-in | safetensors `model.safetensors` (151 MB) + config/tokenizer |
| `unsafe` in our code | None | One `#[allow(unsafe_code)]` — candle's mmaped safetensors loader is unsafe by API |

## Verdict

**Default to candle (pure Rust).** It is as fast here, builds with cargo
alone, keeps `#![deny(unsafe_code)]` everywhere except one documented
mmap call, and avoids the C++ toolchain on firm machines. Keep
`whisper-rs` as a fallback feature: if candle proves slower on larger
models (small/base) or on target hardware, the trait makes the switch a
one-line host change.

## Caveats

- Single sample, single machine, `tiny` model. Re-run with `small` on
  target hardware before a firm-facing release.
- Both backends accept PCM16 WAV chunks only; browser `MediaRecorder`
  output (WebM/Opus) needs a decode step before either backend.
