# Capture

Status: Built, not released. Last updated 2026-12-31.

## What a customer can do

- **Record from a staff page.** Staff select **Record** in the browser. They
  confirm that they have permission. Recording continues while they use
  another app.
- **Get a transcript.** The firm's server transcribes the recording. No audio
  or text leaves the server.
- **Keep or delete.** Staff open **Recordings** to open and search their
  transcripts. **Delete**, then **Delete now**, removes the audio and the
  transcript for good.
- **Try again.** If a transcription fails, the list has **Try again**.
- **Choose how long audio is kept.** Each person chooses on **Settings**, then
  **My recordings**: **Forever**, **30 days**, **90 days** or **1 year**. The
  default is 90 days. A shorter time deletes older audio when you save. The
  period applies only to audio that has a full transcript. Transcripts stay until the owner
  deletes the recording. If a transcription failed, in all or in part, the
  audio is kept. It stays until it is transcribed or its owner deletes it.

## Who can open a recording

Each person sees only their own recordings. No page lets an administrator open
another person's recording. This limit applies inside Linchpin. A person who
controls the server, or a backup and its recovery key, can decrypt recordings.

The server can give the owner a recording's audio (a ZIP file) and its
transcript (a text file). Nobody else can download them, administrators
included. **There is no download button yet.**

## Set up the speech model

[Guided setup](../../deploy/compose/DESKTOP.md#record) turns Record on and
downloads the `openai/whisper-tiny` model. If the download fails, setup still
finishes. See [Troubleshooting](../troubleshooting.md#record).

## When Record is unavailable

A missing or damaged speech model does not stop Linchpin. Neither does a
recording folder that cannot be used. The server checks the model at each start
with one second of silence. While the check fails:

- No new recording can start, and staff do not see the Record tool.
- A person who has recordings can still list and delete them, if the server can
  open the recording folder. Parts wait for their transcript. They are not
  marked as failed.
- **Admin > Recording** says that Record is not available and gives steps to
  fix it. The server checks again each minute. An administrator can also select
  **Try again**.

After the check passes, Record stays until the server restarts. If the model
fails later, parts wait and **Admin > Recording** shows the steps.

If `capture.key` is missing and recordings exist, Capture is unavailable. The
server does not make a new key.

If Linchpin stops three times while it transcribes one part (for example,
because memory runs out), it marks that part as failed. The audio is kept. A
requested stop or restart does not count.

## Limits

- **English transcripts only.** Check each transcript against what was said.
- **Size.** A recording can be up to four hours or 256 MB. Each person can keep
  up to 5 GB of audio.
- **Lost browser.** If a recording gets no audio for 12 hours, the server saves
  the parts that arrived. Audio that the browser did not send is lost.
- **Waiting status.** While a part waits for the speech model, the list shows
  "Transcribing". It does not say that it waits for the model.
- **Audio without a transcript.** The list cannot play it yet.
- **Get permission.** Linchpin ships no legal text. Consent law depends on the
  place. An administrator can add the firm's own text.
- **Backup is manual.** See [Back up and restore](../../deploy/compose/DESKTOP.md#back-up-and-restore).
- **Not tested** with a real microphone, a real meeting, Windows browsers,
  screen readers or the hardware of a firm.
- **No desktop app.** The browser is the only staff app.

## Records

- ADR: [0022 Local meeting capture](../adr/linchpin/0022-local-meeting-capture.md#amendment-record-in-linchpin-web-2026-12-24),
  [0028 Browser-only staff app](../adr/linchpin/0028-browser-only-staff-app.md)
- Progress: [Record in production](../progress/2026-12-24-record-production.md),
  [model download](../progress/2026-12-31-capture-setup-model-download.md),
  [backup](../progress/2026-12-31-capture-backup.md),
  [model faults](../progress/2026-12-31-capture-degrade.md),
  [model sample](../progress/2026-12-31-capture-model-sample.md)
- Code: [capture routes](../../services/app/src/router/capture.rs),
  [capture store](../../services/app/src/capture.rs)

## Next

1. Add the download buttons, the waiting status and playback without a
   transcript.
2. Test a real microphone, browsers and a screen reader. Measure speed and
   memory on firm hardware.
3. Rehearse the packaged install, then ship Capture in a named release.
