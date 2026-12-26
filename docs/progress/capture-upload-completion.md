# Capture upload completion

Browser recording sessions opt in with `POST /app/capture/api/sessions?require_complete_upload=true`.
After the recorder stops and the ordered upload queue has drained, the client sends
`POST /app/capture/api/sessions/{id}/uploads/complete?chunk_count=N` and waits for
the matching count in the response before calling Stop. Completion requires committed
sequences zero through N minus one in the consented recording. The receipt freezes the
upload set. The completion request and successful Stop can each be retried.

The recorder helper already supplies the acknowledged count to its finalize callback.
Browser wiring and the WebM decoder are pending. Existing WAV session creation keeps
its legacy behaviour.
