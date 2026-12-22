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
| `rusqlite` 0.37 `bundled` | MIT OR Apache-2.0 | crates.io | Already used by `services/auth`, `ee/services/share`. |
| `axum` 0.8, `tokio` 1, `serde`/`serde_json` 1, `chrono` | MIT OR Apache-2.0 | crates.io | Already in workspace. |
| `symphonia` 0.6.1 (`mkv` feature only) | MPL-2.0 | [Symphonia `v0.6.1` `LICENSE`](https://github.com/pdeljanov/Symphonia/blob/v0.6.1/LICENSE) (checked 2026-12-22) | Capture E3 choice, unmodified; WebM/MKV demux. Approved for this exact version/feature only — no blanket MPL exception. Not yet added or shipped. |
| `opus-decoder` 0.1.1 | MIT OR Apache-2.0 | [Rusopus `v0.1.1` `LICENSE-MIT`](https://github.com/TadeuszWolfGang/Rusopus/blob/v0.1.1/LICENSE-MIT) and [`LICENSE-APACHE`](https://github.com/TadeuszWolfGang/Rusopus/blob/v0.1.1/LICENSE-APACHE) (checked 2026-12-22) | Capture E3 choice, unmodified; Opus decode. Not yet added or shipped. |
| `hound` 3.5.1 | Apache-2.0 | [`hound` `v3.5.1` `license`](https://github.com/ruuda/hound/blob/v3.5.1/license) (checked 2026-12-22) | Capture E3 choice, unmodified; WAV write. Not yet added or shipped. |

## Pending / not approved

| Dependency | Status |
|---|---|
| `candle` | Approved — see table above. |
| `cpal` | Not needed: Capture uses browser mic capture (`getUserMedia`), not native audio input. |
| OpenAI Whisper original checkpoints | Apache-2.0; not used (ggml MIT weights instead). |

## Capture decision (issue #51)

STT backend: **candle-transformers 0.11** (pure Rust), with `whisper-rs` 0.16.0
as fallback. Both tested on `jfk.wav` 2026-12-22 — see
`docs/progress/capture-stt-assessment.md`.

## Capture decoder stack (E3, issue #53 D3)

Approved 2026-12-22 for the WebM/Opus-to-WAV transcode step: unmodified
`symphonia` 0.6.1 with the `mkv` feature only (MPL-2.0), `opus-decoder` 0.1.1
(MIT OR Apache-2.0), and `hound` 3.5.1 (Apache-2.0). Evidence:
`docs/progress/capture-m0-evidence.md`. The MPL-2.0 approval covers this
stack only; it does not make MPL-2.0 generally approved and does not change
the policy above.

Dependency additions are explicitly deferred: none of these crates is in a
manifest or lockfile, and none is shipped by any app yet. Record them in
`ATTRIBUTION.md` only once a manifest actually depends on them.
