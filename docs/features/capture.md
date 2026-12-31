# Capture

Status: Built, not released. Last updated 2026-12-26.

## What a customer can do

- **Record from any staff page.** Staff select **Record** in the browser.
  Recording continues while they use another app.
- **Get a transcript.** The firm's server transcribes the recording. No audio
  or text leaves the server.
- **Keep or delete.** Staff can open, search, retry and delete their
  recordings. Each person chooses how long audio is kept; the default is 90
  days. The period applies only to audio that has a full transcript. Audio of a
  recording whose transcription failed, in all or in part, is kept until it is
  transcribed or its owner deletes it.

## Limits

- **Setup is manual.** Record appears only if the server's configuration has a
  `capture` block and a Whisper model. The guided setup does not do this. See
  [Record](../../deploy/app/README.md#record-optional).
- **English transcripts only.** Check each transcript against what was said.
- **Get permission.** Staff confirm permission before each recording. Linchpin
  ships no legal text. Consent law depends on the jurisdiction.
- **No backup.** The firm backup does not include recordings. A lost disk loses
  them.
- **Not tested** with a real microphone, Windows browsers or screen readers.
- **No desktop app.** The browser is the only staff app.

## Records

- ADR: [0022 Local meeting capture](../adr/linchpin/0022-local-meeting-capture.md#amendment-record-in-linchpin-web-2026-12-24),
  [0028 Browser-only staff app](../adr/linchpin/0028-browser-only-staff-app.md)
- Progress: [Record in production](../progress/2026-12-24-record-production.md)
- Code: [capture routes](../../services/app/src/router/capture.rs),
  [capture store](../../services/app/src/capture.rs)

## Next

1. Test with a real microphone, Windows browsers and a screen reader.
2. Add model setup to the guided setup.
3. Ship Capture in a named release.
