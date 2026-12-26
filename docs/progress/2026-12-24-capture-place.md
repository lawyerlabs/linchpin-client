# Staff PWA: Capture place

Step 5 of the panel placement plan (#261).

## Changed

- Capture is in the rail when the server has it configured. On a phone it is
  behind More, so the bottom bar keeps five destinations.
- Consent is on the left. Record, Stop and elapsed time are in the workspace
  header. Transcript search and the open transcript are in the workspace.
- Home links to Capture and no longer holds the recorder in a tools panel.
- Audio retention is in Settings, under My recordings, for each person. It is a
  normal form with a Save button and works without JavaScript. The page says
  that a shorter time deletes older audio. The JSON route did not change.
- Switching apps during a recording is still refused.

## Limits

- Browser recording still needs the `capture-webm-trial` build feature.
- Screen readers and real Windows browsers were not tested.
