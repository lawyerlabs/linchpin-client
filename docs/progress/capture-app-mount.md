# Capture backend mount

Capture is opt-in through the app server JSON configuration:

```json
"capture": {
  "data_dir": "/var/lib/linchpin/capture",
  "model_dir": "/var/lib/linchpin/models/whisper-tiny"
}
```

Use a directory accessible only to the app service account. The model directory
must contain `config.json`, `tokenizer.json`, and `model.safetensors`.
Each authenticated staff identity has its own database and audio directory
under `data_dir/staff`. Standalone recordings have no owner metadata and require
an explicit ownership decision before import.

The upload route is `POST /app/capture/api/sessions/{id}/chunks?seq=0&duration_ms=1000`.
This increment accepts canonical mono 16 kHz PCM16 WAV input for Candle. The native
browser recording format, decoder, playback, and shell recorder are pending.

The Capture page preserves the per-staff audio retention setting under
`/app/capture/api/settings/retention`. It defaults to 90 days. Updating the
setting or listing sessions removes expired audio and keeps transcripts.
