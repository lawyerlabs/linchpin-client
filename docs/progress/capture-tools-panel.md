# Capture in the staff tools panel

The signed-in Home workspace exposes Capture beside Ask Assistant when Capture is configured. **Record a meeting** uses the existing panel shortcut: it opens the right panel, selects Capture, and focuses its tab without navigating or changing the centre workspace. Capture also has its own tab; without JavaScript, the same content is available as a native disclosure.

The Capture workspace opens with its Capture tool selected, and its existing per-staff retention setting lives in that panel. There are no microphone requests or Assistant data handoffs in this increment. The panel says browser recording is unavailable until the recorder and host decoder are ready. The custom Sign and Share workspaces are unchanged.

Follow-up: once the mounted API accepts browser audio, put consent, Record, timer and Stop in Capture. Keep a visible Stop action outside the panel while recording if that panel is closed or shows Assistant. Finishing transcription must not replace the centre workspace; only an explicit **Open transcript** action does that. Playback belongs with the transcript.
