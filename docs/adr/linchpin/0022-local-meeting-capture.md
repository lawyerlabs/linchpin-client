# ADR 0022: Linchpin Capture, bot-free local meeting notes

**Status:** Decisions 1–14 are proposed, for a desktop app that [ADR 0028](0028-browser-only-staff-app.md) excludes. The
[amendment for Linchpin Web](#amendment-record-in-linchpin-web-2026-12-24) is implemented.
The operator accepted its key storage and backup rules on 2026-12-24.

**Date:** 2026-12-18

**Amended (2026-12-24):** [ADR 0028](0028-browser-only-staff-app.md) excludes the optional desktop panel (milestone M4)
and a desktop app. Capture's user interface is the browser application.

## Context

Lawyers record client meetings in two ways today. They take notes by hand, or they use cloud meeting bots and note services. A cloud bot joins the call or uploads the audio to a third party. That conflicts with what clients expect of privileged conversations. Linchpin's products are local-first, and a capture tool should be too.

The owner reviewed a draft spec on 2026-12-18. It uses the architecture of fastrepl/anarlog (MIT) as a blueprint only. Under rule 23 (clean room), we study its public design and write our own code. We copy no code, assets or wording.

This is the lowest-priority Phase 0 item. This ADR records the intended shape so that later work starts from agreed limits. It authorizes no implementation.

## Decision

1. **Product.** Linchpin Capture records device audio on the user's machine and transcribes it locally. No bot joins any meeting. Recording starts and stops only on an explicit user command.
2. **v1 scope.** v1 covers:
   - microphone capture, plus system-audio loopback on Windows (WASAPI);
   - batch transcription with local Whisper after recording stops;
   - sessions and transcripts in local SQLite, with audio stored as local files;
   - a read-only CLI and MCP surface;
   - truthful unsupported states (rule 15).
3. **v1 non-goals.** No live transcription, speaker diarization, calendar integration or meeting-app detection. No cloud sync, sharing or bots. No LLM summaries; these are phase 2, limited to bring-your-own-key or local models. No GUI beyond a status view; v1 is CLI-first.
4. **Layout and independence.** Capture is an independent app. It must not depend on Sign, Share or firm Setup crates.
   - `apps/capture`: the app shell (optional status panel, M4).

   **Note (2026-12-26):** [ADR 0028](0028-browser-only-staff-app.md) excludes this app shell.

   - `apps/capture-cli`: the CLI and `capture-cli mcp`.
   - `crates/capture-core`: the session state machine, storage and audio orchestration. State changes go only through registered commands (rule 14), so the CLI and MCP can do everything a panel can.
   - `crates/capture-stt`: a `Transcriber` trait with a pure-Rust `candle` backend preferred over `whisper-rs` (which wraps whisper.cpp, a C++ backend); decided at the M0 licence gate.
   All code is Rust (rule 11). Our code contains no `unsafe` blocks; `unsafe` stays limited to `crates/linchpin-windows-store`.
5. **Audio pipeline.** cpal input feeds a ring buffer. The buffer is written as 5-minute WAV segments. Each segment gets a row in SQLite with its sequence number, duration and checksum.
6. **Platform matrix.**

   | Platform | Microphone | System-audio loopback |
   |---|---|---|
   | Windows | Supported (WASAPI) | Supported (WASAPI loopback) |
   | macOS | Supported (CoreAudio) | Unsupported in v1 (would need ScreenCaptureKit); reported as unsupported |
   | Linux | Supported (ALSA/PipeWire) | Best effort via monitor source; reported when unavailable |
   | NixOS, BSD | Unsupported ([ADR 0011](0011-unsupported-platforms.md)) | Unsupported |

7. **Transcription.** The `Transcriber` trait has one v1 backend, decided at M0: `candle` (pure Rust) preferred, `whisper-rs` only if the M0 licence gate rules `candle` out. Batch mode either way. The user downloads a small or base model into the app data folder. Models never go in Git. We document a CPU floor (AVX2 and FMA). Below the floor, transcription reports `unavailable`; it does not silently fall back to a slower or worse path. Phase 2 may add a backend for a local OpenAI-compatible server behind the same trait.
8. **Storage schema.**
   - `sessions(id, started_at, ended_at, consent_acknowledged_at, source, status)`
   - `segments(id, session_id, seq, path, duration_ms, checksum)`
   - `transcripts(id, session_id, segment_id, model, text, created_at, status)`
   - `notes` is reserved for phase 2.
   `status` is one of `recording`, `stopped`, `transcribing`, `ready`, `failed`. A `failed` transcription can be retried. The repository already uses `rusqlite` 0.37 (bundled) in `services/auth` and `ee/services/share`; Capture should use the same crate and version.
9. **Agent surface.** `capture-cli mcp` follows the existing per-app pattern (see `apps/share-cli/src/mcp.rs`). It refuses to start without `--automation-read-root` and `--automation-write-root`, and refuses file access outside them (rule 18). Session admission follows [ADR 0010](0010-mcp-session-admission.md) once Capture adopts it. The v1 tools are read-only: `list_sessions`, `get_session`, `get_transcript`, `search_transcripts` (SQLite FTS5) and `export_markdown`. No MCP tool starts or stops recording.
10. **Consent and privacy invariants.**
    - Recording starts only on an explicit command. It never starts silently or automatically.
    - `consent_acknowledged_at` is written before the first audio byte is stored.
    - Recording state is always visible. When a GUI exists, changes are announced through a live region (rule 21).
    - v1 makes no network requests except a user-started model download. A CI test asserts that `capture-core` has no HTTP client dependency.
    - Deleting a session removes its audio files and database rows. A test verifies both.
    - Consent law differs by jurisdiction, so the consent notice text is firm-configurable.
11. **Text and accessibility.** User-facing text goes through the translation system with English keys (rule 16). Any panel uses theme tokens, works by keyboard and exposes roles and names (rules 14 and 21).
12. **Licence gate.** cpal and the chosen STT backend (`candle` preferred; `whisper-rs`/whisper.cpp only as fallback) must be checked against `standards/licences.md` before M1 (rule 26). Any that is not listed needs a merged RFC first. Until then the dependency stays out.
13. **Milestones.**
    - **M0 decisions:** dependency licence vetting; decisions on storage and encryption at rest, consent notice and platform matrix.
    - **M1 record:** CLI `start`, `stop`, `status`, `list`. CI uses synthetic audio input, never real microphones. Segment checksums are verified.
    - **M2 transcribe:** fixture WAV with the model stubbed in CI. A real-model test runs only behind a local flag. Failed status is retryable.
    - **M3 agent surface:** MCP tools, FTS search and Markdown export. Automation-root enforcement is tested.
    - **M4 (optional):** an egui status panel meeting rule 21.

    **Note (2026-12-26):** [ADR 0028](0028-browser-only-staff-app.md) excludes M4.

14. **Tiering.** The per-app MCP surface is free, and the desktop app stays open source. A future firm-side Capture server (cross-session search, retention, firm-wide MCP) would be an enterprise feature under `ee/`. That server is outside this ADR.

## Alternatives rejected

- **Cloud meeting bots or hosted transcription:** rejected. Audio and transcripts would leave the firm's control, which conflicts with privilege expectations and Linchpin's local-only design.
- **Live transcription in v1:** rejected for v1. It adds streaming complexity and CPU load. Batch after stop covers the note-taking need.
- **Reuse Share's crypto for encryption at rest:** rejected. Apps must stay independent and must not depend on each other's crates.
- **Port or fork anarlog's code:** rejected by rule 23. Only its public architecture informs this design.
- **Loopback on every platform in v1:** rejected. macOS loopback needs ScreenCaptureKit work. v1 reports it as unsupported instead.

## Consequences

- Lawyers get a meeting-notes tool whose audio and text never leave the device in v1.
- Transcripts stay plaintext at rest until the encryption decision is made. Capture must not ship to firms before then.
- Some firm hardware will fall below the CPU floor and get `unavailable` transcription.
- macOS users get microphone-only capture in v1, and Linux loopback may be missing.
- Agents can read and search transcripts but cannot record. Recording stays a human action.
- No work starts until a firm asks for it. When it does, M0 comes first.

## Open questions

1. **Encryption at rest (blocking before any firm-facing release).** Which scheme and key storage, given Share's crypto is off-limits? Could Capture use its own copy of a shared library in storytold/craft-libs?
2. **Licences / STT backend.** Is `candle` (and Whisper model weights) on `standards/licences.md`? If `candle` is ruled out, fall back to `whisper-rs`/whisper.cpp if those are listed; otherwise a local OpenAI-compatible STT server behind the `Transcriber` trait.
3. **`unsafe` in dependencies.** Confirm the chosen backend keeps any FFI `unsafe` internal (for `whisper-rs` this is a requirement), so our crates need no `unsafe` block or `allow(unsafe_code)`.
4. **SQLite crate.** Confirm `rusqlite` 0.37 bundled is built with FTS5 enabled, or which feature flag is needed.
5. **Consent notice.** What default text ships, and how does a firm configure it per jurisdiction?
6. **CPU floor.** Do target firms' machines meet AVX2/FMA? What share would be excluded?
7. **Retention.** Is there a default retention period, or only manual delete in v1?

## Amendment: Record in Linchpin Web (2026-12-24)

The operator asked for Record on the right of every staff page, ready for
production. Staff use a browser, so the firm's own server records and
transcribes. Decision 10's consent rules still apply. These rules replace
decisions 4, 5, 7 and 8 for Linchpin Web.

1. **Place.** Record is an app-wide tool in the shell. It continues while staff
   use another app (ADR 0027 Decision 6). The strip shows an active recording at
   all times.
2. **Encryption at rest (open question 1).** Audio, words and transcripts are
   AES-256-GCM records from `crates/sealed-store`. Each is bound to its
   recording and part, so files cannot be exchanged. The key is
   `capture.key`, in the recording folder, as `draft.key` is for Sign drafts. A
   copied database or audio file is not readable. A copy of the whole folder is.
   Times, lengths and states are not encrypted. Search opens the transcripts of
   the person who searches; there is no plain index.
3. **Backup.** The firm backup does not include recordings, as with Sign drafts.
   A lost disk loses them.

   **Amended (2026-12-31):** the guided setup's backup (archive format 6)
   includes recordings, transcripts, their key and the speech model.
4. **Parts.** The browser sends a complete WebM Opus file each minute and
   repeats an upload until the server has it. If the browser is lost, the server
   keeps the parts that arrived, and says that the recording was interrupted. A
   recording is at most four hours long.
5. **Transcription.** One thread in the app transcribes for everyone, as parts
   arrive. Stop does not wait for it. A restart continues the work. A failed part
   does not lose the others and can be tried again. The words are English only.
6. **Consent.** Staff confirm permission before each recording. A firm admin can
   add the firm's own text on Admin > Recording (open question 5).
   Linchpin ships no legal text of its own.
7. **Retention.** Each person chooses how long audio is kept. The default is 90
   days. Transcripts stay until the person deletes the recording (open question
   7).

   **Amended (2026-12-31):** only audio with a finished transcript expires. A
   recording whose transcription failed, in all or in part, keeps its audio
   until it is transcribed or its owner deletes it, so that the period never
   destroys the only copy of what was said.
8. **Agents.** `capture-mcp` cannot read these encrypted recordings.
9. **Trial data.** Capture is unavailable while the recording folder holds the
   unencrypted database of the trial. The app does not delete or convert it.

   **Amended (2026-12-31):** this used to stop the whole app. See rule 10.
10. **A fault in Capture does not stop Linchpin (added 2026-12-31).** The app
    opens the folder at start and checks the model in the background with one
    second of silence, so that a damaged model is found before a recording
    needs it. The states are loading, ready and unavailable, with a reason.
    While Capture is unavailable, new recordings are refused with 503 (the
    browser ends a recording on 404), lists and deletion work where the folder
    can be used, and waiting parts are not marked as failed. It checks again
    each minute. Ready is final until a restart, so that a later error does not
    take Record away from a person who is recording.
11. **The key is not replaced (added 2026-12-31).** When recordings exist and
    `capture.key` does not, Capture is unavailable. A new key could not open
    them.
12. **No crash loop (added 2026-12-31).** The app counts on disk the part it
    is about to transcribe. After three deaths on one part, it marks the part as
    failed and keeps the audio. A requested stop (Ctrl-C or SIGTERM) takes the
    count back. The model check is counted in the same way.
