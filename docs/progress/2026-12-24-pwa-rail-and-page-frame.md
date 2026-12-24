# Staff PWA: rail and page frame

Step 1 of the panel placement plan (#261), for the layout in #259.

## Changed

- The rail opens to show names and closes to icons with short visible names. It
  starts open where people look for work, and closed on Sign and Share. A
  person's choice stays for the browser tab's session. Only that layout
  preference is stored.
- Settings sections are below Settings in the rail. Settings stays marked in
  every section.
- A page shows a side panel only when it has content for one. The generic left
  panel and the Assistant placeholder tab are gone.
- A closed side panel leaves no icon strip. A named button in the workspace
  header opens it again.
- Sign out is on Profile. The rail link only opened the Auth account page.
- On a phone, the rail is a bottom bar with Home, Sign, Share, Settings and Menu.

## Limits

- Share link settings and Sign review stay in Tools until their own steps.
- Saved drafts and filed records stay in the Sign workspace until step 2.
- Unfinished work still survives a switch only when Share is opened first. ADR
  0027 governs that change.
- Screen readers and real Windows browsers were not tested.
