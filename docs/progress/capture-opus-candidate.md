# Capture Opus and WebM qualification follow-up

The local `feat/capture-opus-candidate` branches use `opus-rs` at exact
[upstream commit 9a0bf424](https://github.com/restsend/opus-rs/commit/9a0bf4246f8f3a912ec0694fa0e0cd383881c851)
and `webm-iterable` 0.7.1. The Rust commit is newer than the published
0.1.42 crate despite declaring the same version. The app feature remains
disabled by default. The candidate uses registry `webm-iterable` and reads
Matroska's signed discard padding directly, with no local Symphonia patch.

## Results

- All 48 RFC 8251 comparisons passed. These cover 12 streams per channel mode
  and build profile, with mono and stereo in debug and release. Xiph's
  `opus_compare` accepted at least one of the two official references for
  each comparison, including vector 07 in all four cases.
- In debug and release, decoded frame counts matched the FFmpeg/libopus
  reference after resampling. The four padded mono/stereo fixtures with
  10, 20, and 40 ms packets produced 32,000 samples each at 16 kHz. The Chrome
  speech fixture produced 47,040 samples. A 100 ms synthetic tone now guards
  end padding and pre-skip. All 20 crate tests passed in debug and release,
  with a separate passing debug run on Rust 1.95.0.
- The new demuxer rejects the fixture cut inside a WebM block. A prefix that
  ends at a block boundary can still look complete, so the server requires
  the independent upload completion receipt.
- The Linchpin app replayed all six Chrome MediaRecorder speech chunks through
  the wired routes with the staff sign-in test bridge. Before the final
  chunk, upload completion and Stop returned conflict and the transcript and
  search were empty. After completion, Candle saved a transcript and search
  for “lazy dog” returned the same session and text. Candle still transcribed
  “brown fox” as “round fox.”

The trial accepts a single mono or stereo Opus audio track with mapping
family zero, zero header gain, and unlaced WebM blocks. Desktop Edge and
Android Chrome remain to be checked against those constraints. The native
libopus fallback was conditional on failing Rust conformance. This candidate
still requires dependency approval before it can ship. The app proof replayed
Chrome output through the API. Tools panel wiring and WebM-session playback
remain open.

## Reproduction

The conformance driver, output, and padding evidence are in
`/mnt/seagate/romeshh/tmp/capture-followup.rtkVJT`. The original trial report
records the vector archive, comparator version, synthetic Chrome recording,
and Candle model provenance.

Run the local app proof from the client candidate worktree:

```sh
trial=/mnt/seagate/romeshh/tmp/capture-opus-trial.Wwq6Qp
CAPTURE_CHROME_FIXTURES="$trial/chrome/artifacts" \
CAPTURE_CANDLE_MODEL=/home/romeshh/scratch/capture-near-live/candle/model \
scripts/cargo-local.sh test --locked --offline -p linchpin-app --test it \
  --features capture-webm-trial chrome_webm_stop_saves_searchable_candle_transcript \
  -- --ignored --nocapture
```
