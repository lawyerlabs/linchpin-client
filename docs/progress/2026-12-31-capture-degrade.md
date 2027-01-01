# Capture no longer stops the app (2026-12-31)

- A bad model or recording folder makes Capture unavailable and leaves the rest
  of Linchpin up. A one-second silent clip checks the model in the background,
  again each minute until it passes.
- A missing `capture.key` is not replaced while recordings exist.
- Three deaths on one part fail that part and keep its audio. A requested stop
  does not count. The app now stops cleanly on SIGTERM.
- Only audio with a finished transcript expires.
- No new interface element. Staff see the existing "not available yet" text, and
  Admin, Recording shows the reason in its status line and message area.

Tested with simulated models and synthetic audio. Not tested: a real Whisper
model, a real browser or microphone, `docker stop` on a packaged install, and
real memory exhaustion.
