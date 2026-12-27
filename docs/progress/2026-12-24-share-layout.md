# Staff PWA: Share layout

Step 3 of the panel placement plan (#261). It builds on the lists in #263.

## Changed

- Link settings are in Share setup, on the left. Share has no right panel.
- Review is a step in the workspace. The setup stays in view and is read-only.
- Review share, Change and Publish are in the workspace header. Only the actions
  for the current step show. After a failed upload, Publish becomes Retry.
- The status text is below the header, so a failed upload is always in view.
- Sent is a page below Share in the rail. The server makes it from the same
  Share list route. It shows dates, sizes, state and expiry, and says that
  Linchpin cannot read file names or messages.
- Deleting a share asks first, on its own page. If the outcome is unknown, the
  page says so.
- The browser module no longer lists or deletes shares.

Encryption, upload, retry and link rules did not change. No plaintext, key or
password goes to the server.

## Limits

- Sent has no filter or paging. Share still limits the list size and the page
  says how many older shares are not shown.
- Screen readers and real Windows browsers were not tested.
