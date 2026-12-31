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

## When Record is unavailable

A missing or damaged speech model, or a recording folder that cannot be used,
does not stop Linchpin. The server checks the model at each start with one second
of silence. While the check fails:

- No new recording can start, and staff do not see the Record tool.
- A person who has recordings can still list and delete them. Parts wait for
  their transcript and are not marked as failed.
- Admin, Recording says why. The server checks again each minute, so a repair
  needs no restart.

Once the check passes, Record stays until the server restarts. If the model
fails later, parts wait and Admin, Recording says why.

If `capture.key` is missing and recordings exist, Capture is unavailable and no
new key is made. Lists and deletion still work.

If Linchpin dies three times while it transcribes one part (for example, from a
lack of memory), that part is marked as failed. Its audio is kept and staff can
try again. A requested stop or restart does not count.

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
