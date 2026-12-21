# Linchpin Capture — ADR 0022 proposed

ADR 0022 proposes Linchpin Capture, a bot-free tool that records meeting audio on the user's device and transcribes it locally with Whisper. It is a Proposed record only; no code, crates, dependencies or tests exist for Capture.

The build is deferred until a firm asks for it and is the lowest-priority Phase 0 item. Before M1, the cpal, whisper-rs and whisper.cpp licences must pass `standards/licences.md`. Encryption at rest is an open decision that blocks any firm-facing release. The consent notice, CPU floor, FTS5 support in the existing `rusqlite` crate and dependency `unsafe` also remain unverified.
