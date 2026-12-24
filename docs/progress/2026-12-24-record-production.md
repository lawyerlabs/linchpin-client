# Record: production storage, long meetings and recovery

Implements the 2026-12-24 amendment of ADR 0022.

## Changed

- Audio, words and transcripts are encrypted at rest. The `capture-webm-trial` build
  feature is gone; the `capture` configuration block turns Record on.
- The recorder sends one complete file a minute. Before, one file held the whole
  recording and could be at most 200 seconds long, because the decoder counts
  samples at 48 kHz.
- An upload repeats until the server has it. Before, one failure ended the recording.
- Stop answers at once. One thread transcribes as parts arrive, continues after a
  restart, and can retry a failed part.
- A microphone or browser that stops keeps what was recorded, and the list says so.
- Capture lists the recordings with their state, and can open, retry and delete them.
- An admin can set the firm's recording notice.

## Limits

- Transcripts are in English only.
- The guided Compose setup does not configure Record or install a model.
- `capture-mcp` cannot read the encrypted recordings.
- A real microphone, Windows browsers and screen readers were not tested.
