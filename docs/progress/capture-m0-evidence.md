# Capture M0 evidence pack (issue #51)

Evidence only — no production code. Parent spec `capture-crates-cli-v3`
(#30) approved 2026-12-22; licence policy = `standards/licences.md` from
PR #162, accepted as canonical 2026-12-22. This pack records what was
verified, by whom, and what remains open.

## E1 — FTS5 build proof (PASS, rerun 2026-12-22)

`cargo test --locked -p capture` on clean `origin/dev` @ `bf1f8d4`
(detached worktree, rustc 1.100.1):

```
test tests::consent_required_before_chunk ... ok
test tests::fts5_search_finds_transcript ... ok
test tests::purge_removes_audio_and_rows ... ok
test result: ok. 3 passed; 0 failed
```

Resolved: `rusqlite` 0.37.0 (`bundled`), `libsqlite3-sys` 0.35.0. The
bundled SQLite build links and FTS5 search works on this machine.

## E2 — STT backend verdict (decided, PR #162)

Source: `docs/progress/capture-stt-assessment.md` (PR #162, tested
2026-12-22, `jfk.wav`, `tiny` model, CPU only).

| | whisper-rs 0.16.0 | candle-transformers 0.11 |
|---|---|---|
| Pure Rust | No — whisper.cpp (C++) | Yes |
| Licence | Unlicense + MIT (whisper.cpp) + MIT (ggml weights) | MIT OR Apache-2.0 + Apache-2.0 (weights) |
| Result | Correct transcript | Correct transcript |
| Wall time | ~4.4 s | ~3.2 s |

**Verdict: candle-transformers 0.11 default (pure Rust); whisper-rs as
fallback feature.** Both backends are already implemented behind the
`Transcriber` trait. Caveat: single sample, `tiny` model — re-run with
`small` on target hardware before a firm-facing release.

## E3 — Transcode dependency verdict (candidate, two open items)

Decision D3 (#53) requires the host to transcode browser `MediaRecorder`
output (WebM/Opus) to WAV. Candidates checked 2026-12-22 against the
accepted licence policy:

| Component | Crate | Licence | Status |
|---|---|---|---|
| WebM/MKV demux | `symphonia` 0.6.1 (`mkv` feature) | **MPL-2.0** | ⚠️ Not in approved policy — owner decision needed (weak copyleft, file-level) |
| Opus decode | `opus-decoder` 0.1.1 | MIT OR Apache-2.0 | ✅ Licence OK; ⚠️ 0.1.1 (2026-03) — needs a spike decode against real MediaRecorder output before blessing |
| WAV write | `hound` 3.5.1 | Apache-2.0 | ✅ Licence OK |

Rejected: `opus` 0.4.0 (libopus FFI — C toolchain, against the pure-Rust
preference); `symphonia` alone (no Opus codec in 0.6 — `all-codecs` is
aac/adpcm/alac/flac/mp1/mp2/mp3/pcm/vorbis).

**Verdict: candidate stack `symphonia(mkv) + opus-decoder + hound`,
pending (1) owner decision on MPL-2.0 and (2) an `opus-decoder` spike
decode of a real browser WebM/Opus chunk.** Until both close, #53
implementation must not add these dependencies.

## E4 — Browser probe (OPEN)

Chrome/Edge desktop + Chrome Android run of the mounted capture page
(#53 v4) still required. The Orca managed browser was unavailable on
this host (`browser_unavailable`); no browser result is claimed here.
Static inspection only (recorded in #53 spec v3/v4 §2): Stop race,
5-second "5-minute" segmentation, `duration_ms = 0`, `.wav` mislabel of
WebM/Opus bytes, mic tracks never stopped.

## Summary

| Gate | State |
|---|---|
| FTS5 proof | ✅ PASS (rerun) |
| STT backend | ✅ Decided — candle default, whisper-rs fallback |
| Transcode stack | ⚠️ Candidate — MPL decision + `opus-decoder` spike open |
| Browser probe | ⏳ Open — needs real devices |
