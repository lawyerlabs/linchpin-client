# Draft

Status: Built, not released. Last updated 2026-12-26.

## What a customer can do

- **Prepare Ontario civil court documents.** Staff keep the details of a
  proceeding once and use them in each document. The release has a statement of
  claim, statement of defence, notice of motion, notice of application and
  affidavit.
- **Keep versions.** Staff can open earlier versions, and recover a deleted
  item for 30 days.
- **Take the file out.** Staff download the Word file or PDF, or open it in
  Share as an unsent draft.

## Limits

- **Off until an administrator turns it on.** It needs its own licence, a
  signed package and an administrator's approval.
- **No editor in the images from this repository.** Staff can change the
  details of a document and download the Word file.
- **No lawyer has reviewed the documents.** Check each document before use.
  Their appearance in Word was not checked.
- **The factum is not included.**
- **Not tested** in Microsoft Edge on Windows.

## Records

- ADR: [0026 Draft app plugin](../adr/linchpin/0026-draft-app-plugin.md)
- Progress: [Draft plugin](../progress/2026-12-24-draft-plugin.md),
  [activation](../progress/2026-12-24-draft-activation.md),
  [first documents](../progress/2026-12-23-draft-first-documents.md),
  [guided setup](../progress/2026-12-24-guided-setup-plugins-draft.md)
- Code: [Draft routes](../../services/app/src/router/draft.rs),
  [`ee/services/draft`](../../ee/services/draft/Cargo.toml)

## Next

1. Have a lawyer review the documents.
2. Put the editor in the released image.
3. Ship Draft in a named release.
