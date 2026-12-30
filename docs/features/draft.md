# Draft

Status: Built, not released. Last updated 2026-12-30.

## What a customer can do

- **Prepare Ontario civil court documents.** One click on a kind makes the
  document and opens it. The release has a statement of claim, statement of
  defence, notice of motion, notice of application, affidavit and factum.
- **Use one case for many documents.** A case has the parties, the court and
  the lawyer. Staff choose or make the case beside the document, now or later.
- **Decide about a changed case.** A change to a case changes no other
  document by itself. Each document shows the change, and staff use the new
  values or keep the earlier ones.
- **Reuse firm templates.** Publishers prepare and review a reusable Word
  template. Anyone with Draft access can start a document from a published version.
- **Keep versions.** Staff can open earlier versions, and recover a deleted
  item for 30 days.
- **Take the file out.** Staff download the Word file or PDF, or open it in
  Share as an unsent draft.

## Give staff access

An administrator activates and installs the signed Draft package with a Draft
licence. In **Admin → External Plugins → Draft → Staff access**, grant Draft
access to each person who needs it. Enable **Publishes templates** for people
who should prepare, publish, withdraw or delete firm templates. This permission
is off by default. Revoking Draft access also removes publishing access.

## Prepare and publish a firm template

1. Open **Draft → Firm templates → New template**. Name the template and choose
   a Word file (.docx) with placeholders such as `[Client Name]`. Remove all real
   client information, including text in images, before confirming the checkbox
   and selecting **Prepare template**.
2. The firm server screens the file before sending it. If the upload stops,
   correct the flagged content in Word and choose the file again. Screening can
   miss names, facts written in prose and images. Preparation needs a configured
   hosted connection to LawyerLabs. The template file and corrections go to
   LawyerLabs. Filling and exporting drafts stay on the firm server.
3. Review **Fields found** for groups, field types, required status and where
   each field occurs. For a hosted Glimmer proposal, use **Correct the fields**
   and **Send correction** with a request such as “Make Client Name optional.”
   Keep client details out of corrections and check the updated proposal.
   Review **Left as text** and confirm any blanks you want to keep as text.
   Select **Accept fields** to bring the signed package into firm review.
4. Read the marked text and field list. Use **Download Word** to check the
   layout, numbering and pictures, which the review page omits. Under
   **Publish as**, choose **A new template** or select a version to replace,
   then select **Publish**. If the proposal or predecessor changes while you
   work, review the current state before resending a correction or publishing.

## Use, edit and export a draft

- In **New document**, choose a published firm template. The new document has
  its own values and no case. Open **To finish**, fill the grouped fields and
  select **Apply**. Review the result, including any paragraphs Draft flags
  because Apply could not update them.
- Use **Save** and check the save status before closing the tab. If sign-in
  expires with work in the tab, keep it open and sign in as the same person in
  a new tab. Return to the draft and select **I signed in**. If a newer save
  conflicts with yours, you can save your text as
  a new document or open the newer version and discard your changes. The new
  document leaves out unapplied field values.
- Open earlier document versions from **Versions** to read them. Each draft
  keeps the template version it started from, even after replacement,
  withdrawal or deletion. **Withdraw** stops new use of a version.
  **Delete** removes it from the list. Staff can still use published templates
  when the hosted preparation service is unavailable.
- In the embedded editor, press **F6** to move between the document and the
  panels. Press **Shift+F6** to reach the document action buttons.
- Select **Download Word** for a .docx file or **Download PDF** when the
  embedded editor is available.
  If the editor fails to start, you can still apply field changes and download
  Word. Check the exported file before sharing or filing.

## Limits

- **Editor in the staff pilot image.** The pilot build adds it. Published
  pilots up to `0.1.0-pilot.5` do not have it. The dev and firm-stack images do
  not have it.
- **No lawyer has reviewed the documents.** Check each document before use.
- **Synthetic qualification.** A disposable installation exercised hosted
  preparation and an optional-field correction, publication and retained
  versions. Chrome separately passed editor keyboard focus, save and reopen,
  and Word and PDF downloads. Blood Browser could not load the embedded editor.
  Export file checks did not cover layout in Microsoft Word. Microsoft Edge on
  Windows remains untested.

## Records

- ADR: [0026 Draft app plugin](../adr/linchpin/0026-draft-app-plugin.md)
- Spec: [Firm templates in Draft](../specs/draft-firm-templates.md)
- Progress: [Draft plugin](../progress/2026-12-24-draft-plugin.md),
  [activation](../progress/2026-12-24-draft-activation.md),
  [first documents](../progress/2026-12-23-draft-first-documents.md),
  [guided setup](../progress/2026-12-24-guided-setup-plugins-draft.md),
  [start with the document](../progress/2026-12-29-draft-document-first.md),
  [firm template integration](../progress/2026-12-30-draft-firm-template-integration.md)
- Code: [Draft routes](../../services/app/src/router/draft.rs),
  [`ee/services/draft`](../../ee/services/draft/Cargo.toml)

## Next

1. Have a lawyer review the documents.
2. Ship Draft in the next staff pilot, and test it there.
3. Put the editor in the firm-stack images.
