# Draft: pages, editor, service and deployment

Staff can make Ontario court documents in the browser (lawyerlabs/linchpin-ops#79,
ADR 0026).

- **Draft pages:** a list, saved proceedings, new documents, earlier versions,
  delete, and recover for 30 days. A document ID is never in an address.
- **Editor page:** shared details on the left, the document in the middle, details
  and versions on the right. Apply puts all changed details into the document as
  one new version. If the editor cannot start, staff can still download the Word file.
- **Share:** Word and PDF files open in Share as an unsent draft. The Share review
  step stays the same.
- **Draft service:** checks Auth, plugin access and the licence for each request. It
  encrypts all documents, versions and proceedings.
- **After licence expiry:** staff can list, open, download, delete and recover.
- **Deployment:** a `draft` image, the `draft` role in release schema 4, and Draft in
  the dev Compose stack.

The outline and the "Ask Assistant" tab came later: `2026-12-26-draft-panels.md`.
Research also came later: `2026-12-26-draft-research.md`.
The end-to-end proof is in `2026-12-26-draft-end-to-end.md`.

The app sends the editor program files without a session check. They are public code
with no client data. The app sends them only to a browser that accepts Brotli.

`scripts/test-draft-browser.py` tests the pages in Chromium with the real editor, Draft
service and Apply program. Auth, plugin access and Share are fakes. Each part has its own
document: edit and Apply, restore and Share, an ended session, a conflict, a missing
editor, and three window sizes, light and dark. CI does not run it, because CI does not
have the editor bundle.

Known editor defect: after Apply or Restore, Find can show "0 results" for the same words
as before. Other words work. The cause is in `linchpinDocs`, and it needs its own issue.

Not done:

- The operator signed the Draft package (`ee/services/plugins/draft-package/`). Each stack still
  needs a Draft licence, and an administrator must approve and enable Draft.
- The dev images have no editor files. See `docs/operations/dev-images.md`.
- The staff pilot has no Draft service, and its backup has no Draft files.
- No test in Microsoft Edge on Windows, and no legal review of the documents.
