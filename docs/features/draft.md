# Draft

Status: Built, not released. Last updated 2026-12-29.

## What a customer can do

- **Prepare Ontario civil court documents.** One click on a kind makes the
  document and opens it. The release has a statement of claim, statement of
  defence, notice of motion, notice of application, affidavit and factum.
- **Use one case for many documents.** A case has the parties, the court and
  the lawyer. Staff choose or make the case beside the document, now or later.
- **Decide about a changed case.** A change to a case changes no other
  document by itself. Each document shows the change, and staff use the new
  values or keep the earlier ones.
- **Keep versions.** Staff can open earlier versions, and recover a deleted
  item for 30 days.
- **Take the file out.** Staff download the Word file or PDF, or open it in
  Share as an unsent draft.

## Limits

- **Off until an administrator turns it on.** It needs its own licence, a
  signed package and an administrator's approval.
- **Editor in the staff pilot image.** The pilot build adds it. Published
  pilots up to `0.1.0-pilot.5` do not have it. The dev and firm-stack images do
  not have it.
- **No lawyer has reviewed the documents.** Check each document before use.
  Their appearance in Word was not checked.
- **Not tested** in Microsoft Edge on Windows.

## Records

- ADR: [0026 Draft app plugin](../adr/linchpin/0026-draft-app-plugin.md)
- Progress: [Draft plugin](../progress/2026-12-24-draft-plugin.md),
  [activation](../progress/2026-12-24-draft-activation.md),
  [first documents](../progress/2026-12-23-draft-first-documents.md),
  [guided setup](../progress/2026-12-24-guided-setup-plugins-draft.md),
  [start with the document](../progress/2026-12-29-draft-document-first.md)
- Code: [Draft routes](../../services/app/src/router/draft.rs),
  [`ee/services/draft`](../../ee/services/draft/Cargo.toml)

## Next

1. Have a lawyer review the documents.
2. Ship Draft in the next staff pilot, and test it there.
3. Put the editor in the firm-stack images.
