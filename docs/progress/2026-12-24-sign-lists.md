# Staff PWA: Drafts and Filed records pages

Step 2 of the panel placement plan (#261). It builds on the rail in #262.

## Changed

- Drafts and Filed records are pages below Sign in the rail. The Sign workspace
  no longer lists saved work, so the document starts at the top.
- A draft shows its title, state and saved time. A draft without a title shows
  "Untitled request". No list shows an internal ID.
- Each list has a title filter and a sort choice. The server does both, so they
  work without JavaScript. The filter text is sent in the form body, never in
  the address.
- A draft opens from `/app/sign?draft=<id>`. The address holds only the opaque ID.
- Deleting a filed record asks first, on its own page.
- The lists use the same Auth checks as the JSON routes, for the person's own
  work only. The JSON routes did not change.

## Checked

- 200 synthetic drafts and 200 synthetic records at 1440, 1366, 1024 and 390
  pixels wide: no sideways scroll, 13 rows in view at 1366 by 768.
- `scripts/test-sign-browser.py` opens drafts by address. Its thumbnail case
  failed before this change because the Document section was closed; the script
  now opens that section.

## Limits

- Lists have no paging.
- Work delegated by another person is not listed here. The JSON routes still
  accept an owner.
- Screen readers and real Windows browsers were not tested.
