# Panel placement: implementation plan

**Status:** Operator approved D1 to D7 on 2026-12-24. No app code has changed.
**Source baseline:** `origin/dev` at `b71e49b`, 2026-12-24.

## Goal

Make the staff PWA conform to [Panel placement](../../../DESIGN.md#panel-placement)
and the [workspace specification](../../docs/staff-web-workspace.md).

Out of scope: native apps, a working Assistant, and changes to Share encryption,
Sign dispatch or Auth. PR #259 must merge first.

## Decisions

| ID | Approved decision | Used in |
| --- | --- | --- |
| D1 | The shell may keep unfinished Share and Sign work from any start page. This needs an amendment to ADR 0018, which now allows it for Share only. | Step 1 |
| D2 | The rail shows the active app's places, such as Drafts, when the app has two to five of them. It never shows actions. | Steps 4 to 6 |
| D3 | A collapsed left panel leaves no icon strip. The rail holds the control that opens it again. | Step 4 |
| D4 | On a phone, the rail becomes a bottom bar. | Step 8 |
| D5 | Sign out moves from the rail into Profile. The rail link now only opens the Auth account page, so it does not sign the user out. | Step 4 |
| D6 | Draft puts shared details on the left and document details on the right. This needs an amendment to ADR 0026. | Step 9 |
| D7 | The rail has an app-wide Search directly below Home. | Step 7 |

## Steps

Each step is one PR to `dev`, except where noted.

### 1. Keep unfinished work from any start page

**Problem:** the in-memory switch starts only when the first page is a configured
Share page. If the user opens Sign first, a switch to Share loses the title.

- Accept ADR 0027, which amends ADR 0018, in its own PR before any code (D1).
- Start the switch code in `services/app/assets/shell.js` on every signed-in
  page, not only when `#share-compose` exists.
- Supply the session tag on every signed-in page. It is now on `#share-compose`.
- Give Share the same kind of allowlisted start path that Sign has. The switch
  code now starts only Sign's module.
- Cover Settings subpages, which are not in the path allowlist.

**Done when:** Sign and Share drafts survive a switch from any start page. A
changed or rejected session still discards all retained work.

### 2. Give Capture its own workspace

**Problem:** the recorder is a tool in the right panel, and the rail has no
Capture link.

- Add Capture to the rail when the server has it configured.
- Put setup and consent on the left, and the recorder in the centre.
- Move audio retention from `/app/capture` to `/app/settings`. The value is
  stored per person, so it does not belong in the admin sections.
- Keep the block on switching during a recording.
- Keep the truthful "not available yet" state in builds without the recorder.

**Done when:** a user can open Capture from the rail and record in the centre.

### 3. Remove panels that have no content

**Problem:** `page()` in `services/app/src/router.rs` wraps every page without a
grid in a generic left panel and an Assistant placeholder. This hides missing
panels. Settings navigation is in the centre.

- Remove the generic wrapper. Each page states which panels it has.
- Move `admin_nav` to the left panel for Settings and its sections.
- Keep the Settings rail icon selected in every section.
- Remove the Assistant placeholder from the shared shell, Share and Sign.
- Update the tests that expect the placeholder. State the reason in the PR,
  because the specification now requires the opposite.

**Depends on:** step 2, because the generic right panel now holds Capture.

**Done when:** no page shows an empty panel or a placeholder tab.

### 4. Build the two-level rail

- Order the rail: Home, apps, divider, places of the active app, then Settings and
  Profile at the bottom.
- Give each place a URL, so that links and Back work without JavaScript.
- Apply D3 and D5, and correct the specification in the same PR.
- Keep panel state for each app during the session.
- Leave the position below Home for Search. Step 7 adds it.

**Done when:** the rail works by keyboard, and names the active app and place.

### 5. Align Share

- Move Link settings into Share setup on the left. Remove the right panel.
- Move Sent from a left tab to a rail place.
- Make Review a centre step. Keep the left panel visible and read-only.
- Put **Review share** and **Publish** in the centre header.

**Files:** `share_compose()` in `router.rs` and `services/app/share-module/src/dom.rs`.
The module now hides the whole compose view during review.

**Done when:** link settings have one home, and any change invalidates the review.

### 6. Align Sign

- Move saved drafts and filed records to rail places.
- Make Review a centre step. Put **Save draft**, **Review** and **Send** in the
  centre header.
- Leave only field tools on the right.
- Keep the confirmation before a saved draft replaces unsaved changes.

**Files:** `services/app/assets/sign-workspace.html` and
`services/app/sign-module/src/dom/workspace.rs`.

**Done when:** the PDF is the first item in the centre, and Send is not
available without a current review.

### 7. Add app-wide search

Add **Search** to the rail directly below Home. It opens `/app/search`, with the
search field and results in the centre and no side panels.

| Source | First release | Reason |
| --- | --- | --- |
| Pages and Settings sections | Yes | The names are fixed. Show only pages that the user can open. |
| Filed Sign records | Yes, by title | The record list already has titles. |
| Capture transcripts | Yes, when configured | Capture already has transcript search for each person. |
| Saved Sign drafts | Yes, by title | The draft list returns no title now, so this step adds one. |
| Sent shares | No | The list has only a date and size. File names and messages are encrypted, and the server must not receive them. |
| Draft documents | Later | Draft is not in the PWA yet. |

- Each app searches its own data with its existing access checks. Do not build a
  central index.
- Show only the user's own work. Search does not widen access to a colleague's
  work.
- Send the search text in a request body, not in the URL. It can contain a client
  name, and a URL stays in browser history. Do not log it or store it.
- Group results by app. If one source fails, name that source and show the rest.
- State on the page that sent shares are not included.
- Keep unfinished Share and Sign work when the user opens Search or a result.
- Do not show the rail icon before search works.
- Correct the rail order in the specification in the same PR. App-local Search
  in the left panel stays a separate, optional feature.

**Depends on:** steps 1, 2, 4 and 6, because results open the places that they
create.

**Done when:** a user finds a filed record by title and opens it without losing
an unfinished draft.

### 8. Finish phone layout and acceptance

- Apply D4 and correct the specification.
- Fix any tab overlap that remains at 1440px.
- Run the acceptance checks below on all pages.
- Update the prototype, or record that it is historical.

### 9. Apply the rule to Draft

- Write the ADR 0026 amendment (D6) in its own PR.
- Coordinate with the open Draft work in #257 and #258.
- Build the workspace to the rule when Draft enters the PWA.

This step can run in parallel. Its ADR work does not wait for steps 1 to 8.

## Order

```text
#259 -> 1 -> 2 -> 3 -> 4 -> 5 -> 6 -> 7 -> 8
     -> 9 (ADR amendment, in parallel)
```

Steps 1 to 4 change the same shared files, so do them in sequence.
Steps 5 and 6 can run in parallel if step 4 has merged and each stays in its own
module.

## Risks

| Risk | Control |
| --- | --- |
| Retained work is shown to a different user | Keep the ADR 0018 session check. Test session replacement and revocation. The operator reviews step 1 before merge. |
| A layout move lets a stale review be sent | Keep review state in the Rust modules. Test each edit after review. |
| A WASM module cannot find a moved control | Keep element IDs when controls move. |
| Search exposes work to the wrong person | Use each app's existing checks. Test two users with matching titles. The operator reviews step 7 before merge. |
| #258 also changes `services/app/tests/it/main.rs` | Merge #258 first, or put new tests in their own files. |

## Acceptance checks

Run these for every step, with synthetic data only:

- The Rust checks in `AGENTS.md`, and builds of the changed WASM modules.
- Browser checks at 1440, 1024 and 390px in light and dark themes: no horizontal
  overflow, no overlapping tabs and no console errors.
- Keyboard-only use, visible focus, and focus return after a panel closes.
- Links and forms still work without JavaScript, where they do today.
- A progress fragment in `docs/progress/` that states what ran and what did not.

Screen readers and real Windows browsers need separate evidence. Do not claim
them from these checks.
