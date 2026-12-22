# Capture M0 evidence pack (issue #51, spec v3)

Recorded 2026-12-21 on the `feat/capture-pwa` scaffold. This pack is
partial: the licence verdict and browser spike are **open gates**, not
findings. Product code was built on the scaffold anyway (host, PWA,
STT trait, MCP) with a fixture STT backend; do not treat the fixture as
the approved backend.

## (a) Licence verdicts — OPEN (unverified)

`standards/licences.md` was **not found** in `lawyerlabs/linchpin-client`
(no `standards/` directory on `dev`; not located in `linchpin-dev` either
via search). Licence status of `whisper-rs`/`whisper.cpp`, `candle`,
`cpal`, and Whisper model weights is therefore **unverified**. No STT
backend is approved until this file is located and each candidate is
checked against it. The scaffold uses only `TestTranscriber` (no external
deps) and the host uses no `cpal` (browser mic instead).

## (b) FTS5 build — PASS

`rusqlite` 0.37 `bundled` builds with FTS5 in `services/capture`:
`tests` in `services/capture/src/lib.rs` (`fts5_search_finds_transcript`)
create the `transcripts_fts` virtual table and query it via `MATCH`.
Run: `cargo test -p capture`.

## (c) STT backend decision — DEFERRED

No backend passes yet because (a) is open. The `Transcriber` trait in
`crates/capture-stt` is backend-agnostic; `TestTranscriber` is a fixture
only. Decision required before #54 can be closed.

## (d) Browser spike — PARTIAL

The PWA (`services/capture/assets/index.html`) uses `getUserMedia` +
`MediaRecorder` and uploads chunks to the frozen host API. Not yet
verified in a real browser (Chrome/Edge desktop, Chrome Android) — the
manual browser test is recorded in #53's Definition of Done, not done
here.
