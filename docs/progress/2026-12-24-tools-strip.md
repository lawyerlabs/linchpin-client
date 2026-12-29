# Staff PWA: icon strips, and Record on the right

Follows the panel placement plan (#261). The operator rejected its rule D3, that a
closed side panel leaves no icon strip.

## Changed

- A strip on the right shows on every signed-in page that has a tool. App-wide tools
  are above the separator. Tools for the open task or document, now Fields in Sign,
  are below it.
- A closed left panel leaves a strip with one icon for each of its tabs.
- Record is an app-wide tool. It keeps recording while staff use another app, and
  the strip shows "Recording" with the time. A failure opens the tool. Consent is
  still given for each recording. ADR 0027 Decision 6 is amended.
- Capture is now the transcript page.
- On a phone, Record is the last item of the bottom bar. Side panels keep their named
  buttons in the page header.

## Limits

- The Assistant is not in the strip, because it does not work yet.
- Browser recording still needs the `capture-webm-trial` build feature.
- Screen readers, real Windows browsers and a real microphone were not tested.
