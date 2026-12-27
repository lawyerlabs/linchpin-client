# Capture local Opus trial

The two local `feat/capture-opus-rs-trial` branches qualify unmodified
`opus-rs` 0.1.42 against the existing Capture workflow. The client defaults to
WebM disabled. The trial requires the sibling linchpin-libs worktree and the
local Matroska demux patch. The demux patch exposes signed discard padding in
nanoseconds so the decoder can trim at 48 kHz before resampling. The existing
licence exception covers the unmodified demux dependency.

## Evidence

- Padding matched FFmpeg/libopus sample counts in debug and release. The
  four padded mono/stereo 10, 20 and 40 ms fixtures each produced 32,000
  samples at 16 kHz after trim. Fresh Chrome speech produced 47,040 samples.
- The RFC 8251 suite decoded all 12 streams in mono and stereo in each build.
  Xiph's `opus_compare` accepted 44 of 48 against either official reference.
  Vector 07 failed in mono and stereo in both profiles. The installed libopus
  passed vector 07 in both channel configurations with the same packet reader
  and comparator. Keep this decoder local.
- Chrome 157 recorded synthetic Flite speech in six WebM chunks. The mounted
  app replay used its staff sign-in test bridge and the real Candle Whisper
  tiny model. With the final chunk withheld, both completion and Stop returned
  conflict, transcript fetch had no transcript, and search returned no hits.
  After all six receipts and a completion receipt, Stop saved
  “The quick round fox jump is over the lazy dog.” Searching for “lazy dog”
  returned the same session and persisted text. Candle misheard some words.
- This is API replay of Chrome output. Browser Tools panel wiring, WebM audio
  playback, and non-Chrome browser/device acceptance are outside this trial.

## Reproduction

Local evidence and the demux patch are in
`/mnt/seagate/romeshh/tmp/capture-opus-trial.Wwq6Qp`. The synthetic input
recording and metadata are under `chrome/artifacts`. The patch is saved as
`symphonia-discard-padding.patch` and applied to the separate `mkv` directory.
RFC 8251 data came from the [Opus test vectors archive](https://opus-codec.org/static/testvectors/opus_testvectors-rfc8251.tar.gz)
and was evaluated with Xiph's `opus_compare` from Opus 1.5.2. The archive
SHA-256 is `6b26a22f9ba87b2b836906a9bb7afec5f8e54d49553b1200382520ee6fedfa55`.

From the local client trial worktree:

```sh
trial=/mnt/seagate/romeshh/tmp/capture-opus-trial.Wwq6Qp
CAPTURE_CHROME_FIXTURES="$trial/chrome/artifacts" \
CAPTURE_CANDLE_MODEL=/home/romeshh/scratch/capture-near-live/candle/model \
scripts/cargo-local.sh test -p linchpin-app --test it --features capture-webm-trial \
  --config "patch.crates-io.symphonia-format-mkv.path='$trial/mkv'" --offline \
  chrome_webm_stop_saves_searchable_candle_transcript -- --ignored --nocapture
```

Cargo may refresh the lockfile source entry when switching between the
patched trial and the normal build.
