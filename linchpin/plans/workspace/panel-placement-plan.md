# Panel placement: implementation plan

**Status:** The operator approved the four-region layout and asked for the build
on 2026-12-24.
**Source baseline:** `origin/dev` at `b71e49b`, 2026-12-24.

## Goal

Make the staff PWA conform to [Panel placement](../../../DESIGN.md#panel-placement)
and the [workspace specification](../../docs/staff-web-workspace.md).

Out of scope: native apps, a working Assistant, a Bookkeeping app, and changes to
Share encryption, Sign dispatch or Auth. PR #259 must merge first.

## Why the plan changed

The first version was checked with short lists only. A test of the current Sign
page with 200 synthetic drafts and 200 records, at 1366 x 768, showed:

- The PDF starts 9,101 px down the page, below the filed records.
- Each saved draft shows an internal ID as its name.
- A rail with 15 icons needs 778 px of height, so it scrolls.

The layout now has a list state and an item state, and the rail opens to show
names.

## Decisions

| ID | Decision | Step |
| --- | --- | --- |
| D1 | The shell may keep unfinished Share and Sign work from any start page. ADR 0027 must be accepted first. | 6 |
| D2 | The rail opens to show names, with the active app's areas and views below its name. The closed rail shows the apps, and the open app's places as text (changed 2026-12-24, so that Drafts is one click away). | 1 |
| D3 | Replaced on the operator's instruction, 2026-12-24: a collapsed side panel leaves an icon strip. On the right, app-wide tools are above a separator and task or document tools are below it. | 10 |
| D4 | On a phone, the rail becomes a bottom bar with at most five destinations. **More** opens the full rail. | 8 |
| D5 | Sign out moves from the rail into Profile. | 1 |
| D6 | Draft puts shared details on the left and document details on the right. ADR 0026 needs an amendment. | 9 |
| D7 | The rail has an app-wide Search directly below Home. | 7 |

## Steps

Each step is one PR to `dev`, except where noted.

### 1. Rail and page frame

- Make the rail open and close. Show names when it is open, and short names
  below the app icons when it is closed.
- Show the active app's places below its name. Move `admin_nav` there as
  Settings sections, and keep Settings selected in every section.
- Remove the generic left panel and the Assistant placeholder from `page()` in
  `services/app/src/router.rs`. Home keeps a right panel only while it holds the
  Capture tool.
- Replace the collapsed icon strips with reopen buttons in the workspace header.
- Move Sign out into Profile.

**Done when:** no page shows an empty panel or a placeholder tab, and the rail
works by keyboard and without JavaScript.

### 2. Sign lists

- Add `/app/sign/drafts` and `/app/sign/records` as list pages with their own
  URLs. Remove both lists from the Sign workspace.
- Show the title, state and date for each row, with sort and filter.
- Return the title in the draft list. Keep the existing admission and disclosure
  checks.
- Keep the confirmation before a saved draft replaces unsaved changes.

**Done when:** the PDF is the first item in the workspace, and a user can find
one draft among 200 by title.

### 3. Share

- Move Link settings into Share setup. Remove the right panel.
- Make Sent a list page. A row can show only its date, size, state and expiry,
  because the server must not receive file names or messages.
- Make Review a workspace step. Keep the left panel visible and read-only.
- Put **Review share** and **Publish** in the workspace header.

### 4. Sign review

- Make Review a workspace step, with **Send** in the workspace header.
- Leave only field tools on the right.
- Show one main action at a time.

### 5. Capture

- Add Capture to the rail when the server has it configured.
- Put setup and consent on the left, and the recorder in the workspace. Replaced by
  step 10: Record is an app-wide tool on the right.
- Move audio retention to `/app/settings`. The value is stored per person.
- Keep the block on switching during a recording. Removed by step 10.

### 6. Keep unfinished work from any start page

**Gate:** ADR 0027 must be accepted before any code.

- Start the switch code in `services/app/assets/shell.js` on every signed-in
  page, not only when `#share-compose` exists.
- Supply the session tag on every signed-in page.
- Let the switch code start Share's module as well as Sign's.
- Cover the new list pages and the Settings sections.

**Done when:** Sign and Share work survives a switch from any start page. A
changed or rejected session still discards all of it.

### 7. App-wide search

Add **Search** to the rail directly below Home. It opens `/app/search`.

| Source | First release | Reason |
| --- | --- | --- |
| Pages and Settings sections | Yes | Show only pages that the user can open. |
| Filed Sign records and saved drafts | Yes, by title | Step 2 supplies the titles. |
| Capture transcripts | Yes, when configured | Capture already has transcript search for each person. |
| Sent shares | No | File names and messages are encrypted. State this on the page. |
| Draft documents | Later | Draft is not in the PWA yet. |

- Each app searches its own data with its existing access checks. Do not build a
  central index. Show only the user's own work.
- Send the search text in a request body, not in the URL. Do not log or store it.
- If one source fails, name it and show the other results.

### 8. Phone layout and acceptance

- Apply D4.
- Run the acceptance checks on all pages.
- Update the prototype, or record that it is historical.

### 9. Draft

- Write the ADR 0026 amendment (D6) in its own PR.
- Coordinate with the open Draft work in #257 and #258.

This step can run in parallel with the others.

## Risks

| Risk | Control |
| --- | --- |
| Retained work is shown to a different user | Keep the ADR 0018 session check. Test session replacement and revocation. The operator reviews step 6 before merge. |
| A layout move lets a stale review be sent | Keep review state in the Rust modules. Test each edit after review. |
| A list or search shows work to the wrong person | Use each app's existing checks. Test two users with matching titles. |
| A WASM module cannot find a moved control | Keep element IDs when controls move. |
| #258 also changes `services/app/tests/it/main.rs` | Put new tests in their own files. |

## Acceptance checks

Run these for every step, with synthetic data only:

- The Rust checks in `AGENTS.md`, and builds of the changed WASM modules.
- Browser checks at 1440, 1366, 1024 and 390 px in light and dark themes: no
  horizontal overflow, no overlapping tabs and no console errors.
- Every list with 200 items.
- Keyboard-only use, visible focus, and focus return after a panel closes.
- Links and forms still work without JavaScript, where they do today.
- A progress fragment in `docs/progress/` that states what ran and what did not.

Screen readers and real Windows browsers need separate evidence. No user has
tried this layout yet.
