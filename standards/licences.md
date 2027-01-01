# Dependency licences

Policy: a dependency may be added only if its licence is listed here as
**Approved**, or an RFC is merged first. Every entry cites a primary
source checked on the date given. Unlisted dependencies are not approved.

## Approved

| Dependency | Licence | Source (checked 2026-12-21) | Notes |
|---|---|---|---|
| `candle` / `candle-transformers` 0.11 | MIT OR Apache-2.0 | Workspace `Cargo.toml` (`license = "MIT OR Apache-2.0"`); `LICENSE-MIT`/`LICENSE-APACHE` in `huggingface/candle` | Pure-Rust Whisper backend (preferred). |
| OpenAI Whisper weights (safetensors) | Apache-2.0 | Hugging Face `openai/whisper-*` model cards | Used by the candle backend. |
| `whisper-rs` 0.16.0 | Unlicense (public domain dedication) | crates.io API (`license: Unlicense`); upstream `LICENSE` file, `tazz4843/whisper-rs` | Rust bindings; no copyleft. |
| whisper.cpp (via `whisper-rs`) | MIT | `ggerganov/whisper.cpp` `LICENSE` file | C++ engine built by the crate. |
| Whisper model weights (ggml-converted, e.g. `ggml-small.bin`) | MIT | ggml-org model card on Hugging Face (`license: mit`) | Use ggml-org converted weights, not raw OpenAI checkpoints. |
| `rusqlite` 0.41 `bundled` | MIT OR Apache-2.0 | crates.io | Already used by `services/auth`, `ee/services/share`. |
| `axum` 0.8, `tokio` 1, `serde`/`serde_json` 1, `chrono` | MIT OR Apache-2.0 | crates.io | Already in workspace. |
| `opus-rs` at commit `9a0bf4246f8f3a912ec0694fa0e0cd383881c851` | BSD-3-Clause | [`COPYING` at that commit](https://github.com/restsend/opus-rs/blob/9a0bf4246f8f3a912ec0694fa0e0cd383881c851/COPYING) (checked 2026-12-23) | Owner approved 2026-12-23. Capture Opus decode, through `linchpin-stt` feature `webm`. Git dependency; approved for this commit. |
| `webm-iterable` 0.7.1, with its `ebml-iterable` 0.7.1 crates | MIT | `LICENSE` in the published crates; [`austinleroy/webm-iterable`](https://github.com/austinleroy/webm-iterable/blob/main/LICENSE) (checked 2026-12-23) | Owner approved 2026-12-23. Capture WebM demux, through `linchpin-stt` feature `webm`. |
| `zip` 9.10 and `futures-util` 0.3 | MIT; MIT OR Apache-2.0, respectively | Licence files in the published crates; both versions are already locked in the workspace | Capture streams original audio parts in a ZIP with no additional codec. |
| `hound` 3.5.1 | Apache-2.0 | [`license` at `v3.5.1`](https://github.com/ruuda/hound/blob/v3.5.1/license) (checked 2026-12-23) | Owner approved 2026-12-23. Capture WAV writing, through `linchpin-stt` feature `webm`. |
| Rust libraries that `auth-server` and `linchpin-app` use in the staff pilot image, at the versions in `Cargo.lock` | MIT, Apache-2.0 (also WITH LLVM-exception), BSD-2-Clause, BSD-3-Clause, CDLA-Permissive-2.0, ISC, MPL-2.0, Unicode-3.0, Zlib | Licence files in the published crates, collected by `cargo-about` with `deploy/compose/licences/about.toml` (checked 2026-12-23) | Owner approved 2026-12-23 for this image. MPL-2.0 libraries stay unmodified; the image lists their source addresses. A new dependency still needs its own entry. |
| `ort` and `ort-sys` 2.0.0-rc.15 | MIT OR Apache-2.0 | `LICENSE-MIT` and `LICENSE-APACHE` in the published crates; [`pykeio/ort`](https://github.com/pykeio/ort) (checked 2026-12-28) | ADR 0020 amendment. OCR, through `doc-convert` feature `ocr`. No download features; telemetry off. |
| `libloading` 0.9.1 | ISC | `LICENSE` in the published crate; [`nagisa/rust_libloading`](https://github.com/nagisa/rust_libloading) (checked 2026-12-28) | Used by `ort` to load the ONNX Runtime library. |
| Indra Tiny models, `datalab-to/indra-tiny` at `3ad0f39b22b21028792139f257a80986b51ea51b` | Apache-2.0 | [Model card and `LICENSE`](https://huggingface.co/datalab-to/indra-tiny) (checked 2026-12-28) | ADR 0020 amendment. Not in this repository. The larger `datalab-to/indra-ocr` models have a restricted licence and are not approved. |

## Pending / not approved

| Dependency | Status |
|---|---|
| `candle` | Approved — see table above. |
| `cpal` | Not needed: Capture uses browser mic capture (`getUserMedia`), not native audio input. |
| ONNX Runtime library in a Linchpin release | MIT, but it contains third-party parts. Review its `ThirdPartyNotices.txt` before a release contains it (ADR 0020 gate). Until then the operator supplies the library. |
| OpenAI Whisper original checkpoints | Apache-2.0; not used (ggml MIT weights instead). |

## Capture decision (issue #51)

STT backend: **candle-transformers 0.11** (pure Rust), with `whisper-rs` 0.16.0
as fallback. Both tested on `jfk.wav` 2026-12-22 — see
`docs/progress/capture-stt-assessment.md`.
