# Staff PWA: Search

Step 7 of the panel placement plan (#261).

## Changed

- Search is in the rail, directly below Home. It opens `/app/search` and works
  without JavaScript.
- It finds pages by name, Sign drafts and filed records by title, and Capture
  transcripts by their words. It shows only the person's own work, after each
  app's existing access checks. There is no shared index.
- It cannot search Share, because file names and messages are encrypted. The
  page says so.
- If one source fails, the page names it and shows the other results.
- The search text goes in the request body. It is not logged, stored or put in
  the URL.
- A transcript result opens the recording in Capture. The URL holds only the
  recording ID.
- On a phone, Search takes the place of Settings in the bottom bar. Settings is
  behind Menu.

## Limits

- Each source shows its newest 50 results and the full count.
- Transcript results need the `capture-webm-trial` build feature, because there
  is no page to open them on without it.
- Sign titles match part of a word. Transcripts match whole words.
- Screen readers and real Windows browsers were not tested.
