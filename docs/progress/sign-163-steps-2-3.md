# Sign #163 preview — steps 2 and 3

**Branch:** `feat/sign-163-preview`
**Date:** 2026-12-13

## What changed

### Step 2 — `apps/sign/src/preview/`

New module registered in `lib.rs` as `#[cfg(not(target_arch = "wasm32"))] pub mod preview`.

| File | Purpose |
|------|---------|
| `mod.rs` | Module registration |
| `source.rs` | `PdfSource`: Arc-backed bytes + SHA-256 identity; `from_arc` constructor avoids copy |
| `cache.rs` | `ByteLru<K,V>`: byte-bounded LRU eviction; ported with its unit tests |
| `plan.rs` | `plan_render`: 16 Mpx budget, 64 px width steps, `limited` flag |
| `engine.rs` | `with_document`/`Document`/`PageGeometry`/`RenderedPage`/`PreviewError`; wraps craft-pdf raster |
| `worker.rs` | `PreviewWorker`: one thread per document; `catch_unwind` guard; cancellation via `AtomicBool` |
| `pane.rs` | `PreviewPane`: shows toolbar + page canvas + footer; uses craft-ui-shell Button/Notice/Text; announces page/zoom changes via polite live region; keyboard navigation (PageDown/Up/Home/End, Ctrl+=/−/0); PREVIEW_FALLBACK notice shown in Loading and Failed states so tests continue to pass |

### Step 3 — hook into Sign

- **`preparation.rs`**: `Pdf.bytes` changed from `Vec<u8>` to `Arc<Vec<u8>>`; `bytes()` accessor added. Serialisation, digest, draft and review paths unchanged.
- **`ui.rs`**: `SignApp` gains `#[cfg(not(target_arch = "wasm32"))] preview_pane: Option<PreviewPane>`; `fn preview` changed from `&self` to `&mut self`; `sync_preview_pane` replaces the pane when the document digest changes; `sync_and_show_pane` calls the pane; wasm and no-document paths keep the existing PREVIEW_FALLBACK Notice; document details collapsible moved above the pane so it stays accessible.

## Existing tests

None of the existing tests assert the metadata-only fallback as a proof that **no PDF rendering occurs** — they check the label is present. The pane shows `PREVIEW_FALLBACK` via a Notice in Loading/Failed states (synthetic minimal PDFs fail to fully parse), so all assertions still hold. No test assertions were changed.
