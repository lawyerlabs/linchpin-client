# Capture Tools panel and transcript playback

Capture uses the existing Tools tab and centre preview. Staff confirm consent,
start recording, and can see elapsed time and Stop in the Tools panel. The
recorder drains its ordered upload queue, checks every receipt, and confirms
completion with the server before sending Stop. The transcript is searchable
after Candle saves it. The centre stays in place until staff choose
**Open transcript**, and closing the transcript returns to the prior centre
content.

Stop converts the sealed WebM stream to bounded, numbered WAV segments.
Candle transcribes one segment at a time. The app commits playback audio
and the searchable transcript together. The existing staff-scoped audio
route serves byte ranges and retention applies to the playback copy as
well as the original uploads. The player exposes measured audio segment
offsets. Text remains a continuous transcript.

## Browser verification

Verification used the feature-enabled local app, a synthetic staff sign-in
bridge, and a synthetic speech recording through the desktop browsers'
fake microphone input. These were live browser button, network, and native
media-element checks against the mounted routes.

| Browser | Result |
|---|---|
| Chrome 157.0.8103.38, Linux | Recorded for over 30 seconds. Before opening, the centre stayed unchanged. After Stop and explicit opening, the native player advanced, sought to 1.5 seconds, and selected the second WAV at the 0:30 offset. |
| Edge 142.0.3595.94, Linux | Recorded, stopped, searched, explicitly opened the transcript, played the audio, and sought to 1.5 seconds. |
| Chrome 113.0.5672.136, Android 14 emulator | Searched for the transcript recorded in desktop Chrome, opened it explicitly, played it, and sought to 1.5 seconds. The browser requested WAV byte ranges. The player fit the mobile pane and Close restored the centre. |


Both desktop browsers restored the prior centre content on Close, surfaced
microphone denial, and handled a failed upload without completing a
transcript. The separate Chrome chunk replay test also withheld the final
upload, verified conflict responses and empty search, then completed
successfully and checked staff-scoped WAV range access. The PCM and recorder
fixtures are synthetic. Candle's recognition varies with the fixture.

A full 30-second segment initially failed in Candle because mel
preprocessing adds padding beyond the encoder window. The shared backend
now caps padded mel frames at the configured encoder window and refuses
audio longer than one input window. The Chrome recording and second
timestamp above passed with this fix.

Android verification used the Chrome app bundled in the Google Play emulator image. The device build reported Android 14. The check covered playback of existing audio.

Local browser driver, evidence JSON, and screenshots are under
`/mnt/seagate/romeshh/tmp/capture-browsers.p6THCl`. The mounted test provides
the loopback-only `capture_browser_harness` when invoked with
`--features capture-webm-trial`, `CAPTURE_CANDLE_MODEL` and
`CAPTURE_BROWSER_HOST`. The driver uses a loopback TLS proxy.

The WebM capability remains disabled by default on the local candidate branches.
