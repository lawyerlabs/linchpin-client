# ADR 0018: Staff workspace browser enhancements

**Status:** Accepted by the operator on 2026-12-16. Amended on 2027-01-01 to
allow one pinned editor script (Decision 4). Amends only
[ADR 0014](0014-staff-browser-access.md) Decision 5. Part of
#273 (internal); implemented in
#353 (internal).

## Context

Staff Web is a Rust-rendered, same-origin application. The approved workspace
requires tabs and panel focus that work with the browser's accessibility tree,
local file inspection, and keeping an unfinished Share in the same tab when
staff move to another workspace. A full document navigation destroys the
selected browser files and the in-memory Share review. Recovering those files
after navigation by storing them is not part of the product decision.

ADR 0014 permits handwritten browser code for the service worker, updates and
form/leave protection, not the additional presentation and navigation above.

## Decision

Allow dependency-free, same-origin browser enhancement code in the Staff Web
shell for these specific tasks only. Task 4 is the one exception to
"dependency-free":

1. Operate server-rendered workspace tabs, disclosures, collapse/reopen
   shortcuts, focus, and text summaries of visible state. Keep ordinary links
   and native controls usable when an enhancement is unavailable.
2. Inspect selected Share files locally and append to the browser's file
   selection. Show metadata for unsupported previews. Raster preview object
   URLs are images only under Staff Web's CSP and are revoked when replaced or
   discarded. They are not uploaded, cached, or opened as active documents.
3. Retain the browser views needed to switch away from an unfinished Share
   and return within the same signed-in tab. Fetch the allowlisted same-origin
   route without caching and recheck authorization and session equality before
   showing a retained view. A rejected or changed session discards retained
   work. A missing connection does not count as permission to reopen it. Use
   only the existing product WASM boot paths; do not embed or execute scripts
   sourced from a fetched workspace. Sign's service-owned recovery is unchanged.
4. Load the pinned rich-text editor script from `linchpin-editor`, only in the
   app that sends email replies and the app that manages tasks, and only on a
   page that shows the editor. The script is built from exact package versions, has its licences beside it, and
   is served from the same origin. The server cleans each submission again.
   Without the script, the page shows a plain text box that can still be saved.

No other app can use task 4 until this record names it. Task 4 does not allow a
second editor, another package, a script from another origin, or a change to
`script-src 'self'` or `style-src 'self'`. A new version of the script needs its
own reviewed pull request.

This does not allow browser implementation of Auth, product admission, Share
cryptography, Sign preparation or dispatch, licensing, durable drafts, or
change to the product review boundary. These stay in Rust services and modules.
Do not persist sensitive files, keys, notes, identity, or protected pages in
browser storage or service-worker caches. Do not promise reload or restart
recovery for Share. Do not relax script, connection, framing, or navigation
restrictions to support these enhancements. Except for the apps that task 4
names, do not extend the exception to other apps. Do not extend it to general
client-side frameworks.

## Alternatives and consequences

- **Keep full document navigation:** smaller implementation, but loses the
  required same-tab Share state or forces staff to abandon switching.
- **Move presentation and navigation into another Rust/WASM module:** keeps
  handwritten JavaScript out of those interactions, at the cost of an extra
  module and build/deployment requirement for controls native HTML can expose.
- **Proposed scoped enhancement:** no new runtime dependency or persisted
  draft store. It needs browser regression tests covering same-session return,
  session replacement and revocation, keyboard focus, safe reload/update, and
  independent Sign/Share review and recovery. Use the Windows and screen-reader
  tracks for platform evidence; this amendment is not release qualification.
- **Pinned editor script (2027-01-01):** staff can write formatted text with a
  maintained editor. The script has a build step in `linchpin-libs`, which is
  an exception to ADR 0014 Decision 5. The cost is about 640 KB of script, before compression, on
  the pages that show it, and its packages must be kept current.
