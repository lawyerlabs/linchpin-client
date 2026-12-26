# Draft investigation responsive layout

The standalone Draft demo serves the shared browser tokens from its local
origin. Its workspace and field panel use the shared palette, type roles,
control size, and focus colour. The desktop layout keeps three columns and keeps Apply visible while the field
panel scrolls. Below 60rem the editor, fields, and Apply follow normal page flow. Form rules apply only to
the field panel, and paint containment prevents the embedded editor's invisible
caret input from widening the page after a resize.

The existing embedded-editor Playwright check passed in installed Chrome with the
built `fix-locked-content` WordCraft assets and synthetic affidavit. It verified
desktop editing, Apply, preservation of staff text, the locked-title guard, and
preservation on refused Apply. It checked editor width, no horizontal overflow,
and keyboard tabbing in the field panel at 640, 390, and 320 CSS pixels. No CSP,
page, or cross-origin request errors were reported. This was the embedded-demo
check, not the full Draft investigation or a browser-zoom qualification.

A separate Chromium run used the browser's tab zoom API at 200% with dark
appearance and the loaded editor. The logical width changed from 1440px to
720px, the editor and fields stacked, the page matched the viewport width, and
Apply took keyboard focus. The field panel resolved to the shared dark surface.
