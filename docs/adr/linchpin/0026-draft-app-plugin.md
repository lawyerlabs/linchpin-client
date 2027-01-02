# ADR 0026: Draft, a Linchpin app plugin for court documents

**Status:** Accepted by the operator on 2026-12-22. The operator, as Auth owner,
approved decisions 5 and 6 on the same date. Built; not qualified. This record
authorizes no implementation merge, licence issuance, payment, deployment or use
of real client data.

**Amended:** 2026-12-22, on the operator's instruction. Decisions 1, 7, 8 and 9
now separate the document layout from its content. The operator accepts the
amendment by approving its PR.

**Amended again:** 2026-12-22, after the first test in lawyerlabs/linchpin-ops#101.
Decision 7 now says how Apply finds damage and which fields staff can delete. The
operator accepts this amendment by approving its PR.

**Amended a third time:** 2026-12-23, on the operator's instruction. Decisions 1, 7,
8 and 11 now let each LegalX file define its own fields and rules. Draft has no code
or settings for one kind of document. The operator accepts this amendment by
approving its PR.

**Amended a fourth time:** 2026-12-23, on the operator's instruction. Decision 11
now leaves the hand-off to Sign out of the first release. Decision 8 now lets a
release include content before a lawyer reviews it. The operator accepts this
amendment by approving its PR.

**Amended a fifth time:** 2026-12-24, on the operator's instruction. Decision 9
now puts the details that documents share in the left panel and the details of one
document in the right panel. The operator accepts this amendment by approving its
PR.

**Amended a sixth time:** 2026-12-26, on the operator's instruction of 2026-12-24.
Decision 7 now says what Apply does when a paragraph that staff own lost the marker
of a field. The operator accepts this amendment by approving its PR.

**Amended a seventh time:** 2026-12-29, on the operator's instruction. Staff now start
with the document, not with a saved proceeding. Decision 6 now links a document to a
case. Decision 9 now gives the panels new contents and moves Apply out of the header.
Not built. The operator accepts this amendment by approving its PR.

**Amended an eighth time:** 2026-12-29, on the operator's instruction. Decision 8 now
lets the Draft service get signed content from LegalX and keep a local copy. It applies
after the first release. Not built. The operator accepts this amendment by approving its
PR.

**Amended a ninth time:** accepted by the operator 2026-12-29. Decision 8 lets a firm use
its own Word documents as templates. A LawyerLabs hosted service converts and signs them.
Decisions 1 and 5 change to match. Only the package check and fill are built.
[The spec](../../specs/draft-firm-templates.md) holds the detail and the open decisions.

**Date:** 2026-12-22

**Issue:** lawyerlabs/linchpin-ops#80, part of lawyerlabs/linchpin-ops#79

Amends [ADR 0007](0007-firm-plugin-host.md),
[ADR 0014](0014-staff-browser-access.md) decision 5,
[ADR 0015](0015-firm-container-stack.md) and
[ADR 0019](0019-per-module-entitlements.md). Builds on
[ADR 0013](0013-auth-service-admission.md) and
[ADR 0023](0023-single-admin-console.md).

## Context

Firms prepare several court documents for one proceeding. Each document repeats
the court, file number, parties and lawyers. Staff need a Word-like editor in
the Linchpin browser application, and client data must stay in the firm's stack.

**Draft** gives staff that editor. The firm chooses to install it and buys it
separately.

The editor is WordCraft, compiled to WebAssembly in the public
`lawyerlabs/linchpinDocs` repository. A test opened, edited and saved one
synthetic affidavit under the application's security policy. That test used
Chromium on Linux only. Microsoft Edge, Microsoft Word, real court documents and
use inside the application are not tested. The editor file is about 117 MB, or
40 MB compressed.

Current records do not allow Draft:

- ADR 0007 permits plugins that return structured results, not pages.
- ADR 0014 decision 5 limits browser code to small helpers. It rejected
  WebAssembly applications for the first release because of screen readers.
- ADR 0015 has a fixed list of release images.
- ADR 0019 has a closed list of paid modules.

## Decision

### 1. Scope of the first release

Draft prepares Ontario civil court documents. The first release needs these six:

1. statement of claim
2. statement of defence
3. notice of motion
4. notice of application
5. affidavit
6. factum

A release can include more court documents from the LegalX library, if each one
meets decision 8 and uses the existing layout parts. A new document is a
new data file. It needs no new code.

Draft fills in the shared details, standard wording, signature block and
backsheet, where the document needs them. Staff write the facts, claims and
arguments. Staff can download Word or PDF, or start a Share draft.

Contracts are planned for the second release. These items are not in the first
release: a hand-off to Sign, AI-written content, a live LegalX connection, access
or grouping by matter, court e-filing, live co-editing and mobile editing.

After the first release, Draft also prepares any document of a firm, from a
firm template under decision 8. This includes a contract, such as a retainer. It includes no
choice that switches a clause and no wording that AI writes.

### 2. Draft is an `app` plugin

- Add one plugin type, `app`. Only Linchpin makes and signs a plugin of this
  type. A firm cannot upload one. Reason: a page on the staff origin can act
  with the signed-in person's access.
- An administrator manages Draft in **Admin, External Plugins**: activation,
  approval, staff access, disable, uninstall and audit.
- Draft's pages, service, editor, layout and content are part of the signed Linchpin
  release. Installation turns them on. It downloads no code and does not use the
  plugin runner.
- The app plugin signature uses its own key and signature domain. It does not
  replace the firm's approval.
- Draft is off until a firm installs it. When it is off, its menu entry is
  absent and every Draft route is refused.
- All other plugins keep the ADR 0007 rules. They return no pages and receive no
  document content. A plugin shown inside Draft receives no document text, party
  name, file name or draft ID, unless staff type or select that value to send it.

### 3. Draft has its own licence

- Add `draft` to the closed `LM1` module list in ADR 0019 decision 1. The firm
  buys it once for its deployment. It has no usage limit, so a `draft` receipt
  that has `monthly_limit` is invalid.
- Draft needs an active `draft` receipt. It does not need `external_plugins`,
  and `external_plugins` does not grant Draft. `LP2` grants neither.
- A third-party plugin inside Draft, such as CanLII, still needs
  `external_plugins`.
- The plugin service verifies the receipt. The Draft service asks it before each
  operation.

| State | Draft behaviour |
|---|---|
| Active | All functions work for the selected staff. |
| Expired, or the receipt cannot be verified | Staff with Draft access can list, open, download, delete and recover drafts. All other functions are refused, and the page shows the reason. |
| Never activated | Draft cannot be installed. |
| Plugin service or Auth does not answer | Every Draft operation is refused, because staff access cannot be checked. |

This differs from the general rule that pauses expired plugins. Reason: a firm
must always be able to get its own client documents.

### 4. A separate Draft service stores the documents

- Add the Rust service `ee/services/draft`. It owns drafts, versions, saved
  proceedings, their encryption key and their audit events.
- `linchpin-app` renders pages and forwards requests. It keeps no Draft data and
  no delegated token after the request.
- Encrypt all Draft data at rest with authenticated encryption. The service
  creates its key once, in private service state. Saves are atomic and need the
  current revision number.
- Nothing goes to a Linchpin-operated service. Data leaves the firm's stack only
  when staff start an explicit action, such as Share or research.

ADR 0017 rejected a separate draft service for Sign. Draft differs in four ways:

| | Sign drafts | Draft |
|---|---|---|
| Life | Expire after 30 days | Kept until staff delete them |
| Backup | Not in the backup | In the backup |
| Content | One PDF | Editable Word files, versions and proceedings |
| Licence | Outside `ee/` | Paid module in `ee/` |

The Draft service must also open Word files that can be malicious. That work must
not run in the process that holds every product's service credentials.

### 5. Access

- An administrator selects the staff who can use Draft. The default is nobody.
- The owner can open their own drafts and saved proceedings.
- An administrator can link a member to an owner. The linked member can open
  **all** of that owner's drafts and saved proceedings. The linked member must
  also have Draft access.
- A Draft link is separate from a Sign link. An existing Sign link does not give
  access to Draft. Links are one-way and not transitive. Administrators have no
  automatic access.
- Add the audience `linchpin:draft:staff` and these operations:
  `draft.document.create`, `read`, `save`, `list`, `export`, `delete` and
  `recover`, and `draft.proceeding.create`, `read`, `save`, `list` and `delete`.
- For each request, the service checks Auth, then the plugin approval, licence
  and staff access, then the owner or link.

**Known risk:** access is by owner, not by matter. A person who is linked for one
client can also open the owner's other client files. Draft therefore cannot apply
an ethical screen between matters. The link page must state this before an
administrator confirms a link. Access by matter needs a later decision.

**For firm templates:**

- An administrator chooses the staff who can publish templates. The default is nobody.
- All staff with Draft access can use a published template. A template belongs to the firm,
  so it has no owner. A Draft link gives no access to templates.
- Add the operations `draft.template.create`, `read`, `save`, `list` and `delete`.

### 6. Cases

The pages say **case**. The service, its operations and its audit events keep the name
`proceeding`.

- A case holds the court, court location, file number, parties and lawyers.
- **Staff start with the document.** They choose its type, and the editor opens. There
  is no page for details or review before the editor. A document can have no case, and
  its missing values stay marked in the text.
- A document has at most one case. The service stores that link. The case and the
  document have the same owner.
- Staff can choose, make or change the case while the document is open. Draft offers
  only the cases of a type that the document allows. For a new case, the document sets
  the type if it allows only one. Otherwise, staff choose it.
- The document copies the values of its case. To choose or change the case is an Apply,
  with all the rules of decision 7.
- **A change to a case never changes another document by itself.** Reason: that document
  can be served or filed already. When staff open such a document, the page says that
  the case changed. Staff can see each old and new value, then apply them or keep the
  old ones. If they keep them, the page does not ask again until the next change.
- A case groups documents. It gives no access. The panel lists only the documents that
  this person can open under decision 5.
- To delete a case does not delete its documents. They keep their values and have no
  case.
- Documents from before this amendment have no case. Draft does not guess one. Staff can
  choose it.
- The same encryption, backup and audit rules apply to cases and drafts. An audit event
  records each new or changed link.
- A case is not a matter. Draft has no matters. They need a later decision.

### 7. Documents, versions and limits

- After the editor saves a document, its DOCX is the only source of the text that
  staff write.
- The saved field values are the source of the layout parts, the named fields and
  the locked paragraphs that depend on an answer. These are locked in the editor.
  Staff change them in the side panels.
- **Apply** saves the document, then the Draft service rebuilds the layout parts,
  updates the named fields, and adds or removes the paragraphs that the answers
  decide. It does not change other text. The result is a new revision, and the
  earlier version stays recoverable.
- Only a locked paragraph can depend on an answer. Reason: a changed answer must
  not delete text that staff wrote.
- Staff can also add or take out a suggested paragraph. Apply never removes a
  paragraph that staff changed.
- Draft keeps the value of a field that does not apply any more, so that staff can
  change an answer back. **That value must not be in the Word file or an export,
  including in hidden data.** Apply refuses a file where it would stay.
- Apply needs the current revision. It compares each layout part and named field
  with the saved field values. If one does not match, or a layout part is missing,
  Apply refuses, names the problem and changes nothing. Reason: text typed beside
  a locked part can move into it when the editor saves. The file alone does not
  show this, and a rebuild would delete that text.
- Staff can delete their own paragraph with a named field in it. Apply accepts
  that. A named field in locked text cannot be deleted.
- Staff can also remove only the marker of a field in their own paragraph. The old
  value then stays as plain text. If the value changes, Apply continues, and returns
  a warning with the paragraph and the field. It does not refuse, because staff can
  remove a marker on purpose. The warning does not change the document. The page
  shows it until staff say that they checked the paragraph.
- **Known limit:** Draft finds such a paragraph by the text that Draft wrote. If
  staff also changed its words, there is no warning. A later Apply also does not
  find it, because its value is then two values old. The page tells staff to check
  names and dates in text that they wrote or changed.
- Apply uses the `draft.document.save` operation. It adds no new permission.
- Keep the last 20 versions of each draft. Automatic saves do not count.
- Keep drafts until staff delete them. A deleted draft or proceeding can be
  recovered for 30 days. Then the service deletes it permanently. A copy can
  remain in a firm backup until that backup is removed.
- The largest document is 10 MB. The service also limits expanded size and file
  count. It refuses macros and files that are not DOCX.
- If two tabs edit one draft, the second save is refused and neither version is
  lost.
- Firm backups include drafts, versions, proceedings and the key.
- Audit events hold the person, time, action, draft or proceeding ID, and result.
  They never hold document text, party names or file names.

### 8. Layout and content

A court document has two sources:

| Part | Source |
|---|---|
| **Layout:** court heading, parties, signature block, jurat and backsheet | Shared layout parts in Linchpin, filled from the field values |
| **Content:** headings, prescribed wording, starting paragraphs and prompts | JSON from LegalX |

- LegalX is the master library for content only. It holds no layout, finished
  document or client data. The JSON format is `court-template/v1`.
- One content file is one document. It holds the title, wording, prompts, its own
  fields with their labels, and the rules for when each paragraph applies. It names
  the layout parts that it needs.
- Draft holds what documents share: the proceeding fields, the layout parts, how
  each type of field prints, and what stops an export.
- **No code, contract or setting in Draft can name one kind of document.** A test
  checks this.
- The file that defines a field also defines when it applies. Draft calculates this
  in one place. The form, the document and the export use that result.
- Draft refuses content that names an unknown part, field, option or rule.
- The Draft service builds the DOCX with the shared `craft-docx` library, at the
  same version as the editor. Do not write a second DOCX writer.
- Each layout part and named field is a locked content control with a fixed tag.
  Prescribed wording is also locked.
- In the first release, each Linchpin release includes a fixed copy of the content.
  "Content from LegalX" below replaces that copy later. In both cases Draft does not
  contact LegalX to create a document, and staff need no LegalX sign-in.
- A release can include a document before a lawyer reviews it. Staff can use that
  document for real client work, and Draft shows no warning. The lawyer who uses a
  document is responsible for it. Linchpin gives no legal advice.
- The operator does the legal review after production is reached. An Ontario lawyer
  then approves the exact content, the layout parts that it uses and one finished
  example, against the current official form and rules.
- Each document in a release must name its official source and form version date.
  If there is no official form, the source is the rule, and the date is when its
  current text came into force.
- The record holds the template ID, version, form version, layout version and
  SHA-256 digests. It also holds the reviewer and approval date, if there is an
  approval. **The record must not claim a review that did not occur.** Draft refuses
  an approval that is incomplete or does not match the content.
- Content must hold no client data and no stored field values.
- Each document records its template ID, version and layout version. A later
  change to the content or layout does not change existing documents. Apply uses
  the recorded layout version, so a release must keep earlier layout versions.
- While the content is in the release, a correction needs a new Linchpin release.
  Draft must let staff see the date of the form version that a document uses.

**Known limit:** the locks apply in the editor. Staff can remove them in Microsoft
Word after a download.

**Content from LegalX, after the first release**

- The Draft service downloads the content from LegalX and keeps a local copy. New
  documents use only the local copy. A LegalX outage does not stop work.
- One key for each firm gives access. It is a secret of the stack. Staff do not sign in
  to LegalX, and no page or browser gets the key.
- The service sends the firm key, the release number that it has, and the contract
  version that it can read. It sends no document, case, value, staff name or usage count.
- LegalX publishes a numbered release: the release list, its files and one signature
  over the list. The list holds the SHA-256 digest of each file.
- The signing key is only for Draft content. Its public key is in the Linchpin release.
  A LegalX server that can send files must not hold the private key.
- The service checks the signature, each digest, the contract version and every rule of
  the Draft contract. If one check fails, it keeps the complete earlier release and
  tells the administrator. It never uses a part of a release.
- The service refuses a release number lower than the one that it has.
- The service checks for a release once each day, and when an administrator asks. An
  administrator can turn the daily check off. An administrator can also install a
  release from a file, for a stack without access to LegalX.
- A new release is offered for new documents only. A document keeps its recorded
  template ID, version and layout version. The service keeps each version that a
  document uses, including deleted documents that staff can recover.
- LegalX can withdraw a version. Draft then does not offer it for new documents, and
  shows a message on each document that uses it. Those documents still open, save,
  apply and export.
- If the firm key ends, the local copy stays and new documents still work. The `draft`
  receipt alone decides if staff can make documents.
- The firm backup includes the local copy.
- The Draft service has no direct internet access. A proxy in the stack permits only the
  LegalX content host, as for the research backends in ADR 0015.
- The download is a plain signed file over HTTPS, not an MCP call. No AI agent takes
  part. LegalX can offer the same content through MCP for other uses.
- The layout parts stay in Linchpin. Content that needs a new layout part, field type or
  rule needs a new Linchpin release first.
- When this is built, the repository keeps only the synthetic test content. Until then
  the fixed copies are in `ee/`.

**Firm templates**

This part does not change the rules above for Linchpin and LegalX content.

- A firm template is a package: a Word file with a locked content control at each field, a
  JSON file with the fields in groups and the digest of the Word file, and a signature. The
  [contract](../../../linchpin/contracts/draft/firm-template-v1.md) gives the rules.
- It has no court part, form source or legal review by Linchpin. The firm is responsible for
  it. The alternative "one master Word file for each document" stays rejected for court
  content only.
- The firm supplies a document with placeholders, not a document of a real client. Before an
  upload leaves the firm, Draft warns and stops on a likely client document. Software cannot
  guarantee this check.
- LawyerLabs converts the document in a hosted service: clean, find blanks, Assistant,
  correction by conversation, mark and sign. **This replaces the earlier rule that the AI
  stays on the firm server.** The upload and the conversation leave the firm.
- The hosted service uses a model that LawyerLabs runs itself. No outside AI provider gets an
  upload. No person at LawyerLabs can open an upload through the service. This is not a claim
  that an administrator of the server has no technical access.
- Firms convert documents themselves from the first release. A manual converter command is an
  internal test tool only.
- The template signing key is separate from every other key and is kept on the hosted server.
  Its rotation, and the public key in the firm release, are not decided.
- The firm server needs outbound HTTPS to one LawyerLabs host to convert a document. It
  checks the signature, approves, publishes, stores, fills and exports. Filled documents and
  client values never leave the firm. Published templates work without the connection.
- Fill and Apply change only the content of the field controls. They do not write the Word
  file again from a document model, so the firm's layout stays.
- Each field has a key that does not change, so that a later release can fill it from a client
  or matter. That release needs its own decision.

**First gate:** before staff use a firm template, a filled synthetic document must open in the
editor and in Microsoft Word without a repair message and without a change of layout.

**First gate:** before other work uses this design, a test must build an affidavit
with a court heading, jurat and backsheet, and several parties. Apply must change
the parties and keep the staff text. The file must open in the editor and in
Microsoft Word without a repair message. If the test fails, review this decision.

### 9. The editor page

This narrows ADR 0014 decision 5 for one page.

- Only the Draft editor page can load the editor module. All other Draft pages
  are server-rendered HTML.
- The only added JavaScript is the generated module loader and a small, reviewed
  bridge for open, save, Apply, status and errors. It comes from the same
  origin, and it has no framework.
- Editor files have content-hashed names and are compressed. The browser's normal
  cache can keep them. The service worker does not cache them, or any Draft page
  or response.
- The editor contacts no other origin. Build it without community, update,
  account and sharing functions. Keep the required licence notices.
- The first-load target is 15 seconds on the firm's slowest supported computer.
- The default language is Canadian English. US, UK and Australian English are
  also included.
- **Known limit:** screen readers do not work in the editor canvas. The operator
  accepted this for now. All tasks outside the canvas must work with only a
  keyboard.
- If the editor cannot start, the page says so and still offers the Word file.
- There are two side panels. Both are server-rendered HTML, and staff can close each one.
  - **Left, setup:** two tabs. **Case** has the name of the case and these groups:
    Documents, Parties, Court, Our lawyer and Others to serve. Without a case, it lets
    staff find or make one. **Outline** has the headings.
  - **Right, the open document:** **To finish** has the missing values, the other fields,
    the answers and the suggested paragraphs, with their full text. **Versions** and
    **Research** are beside it. The panel starts closed.
- A group opens in place, as a step of the firm setup does. Its row shows a state or a
  count while it is closed: Done, Not set up, Needs attention, Optional or, for example,
  1 of 3. **Done** means only that the required fields have values.
- A new case and a saved case use the same groups, with one **Save case** for all of them.
  If a value is refused, the group with that value opens.
- **Save case** changes the case and the open document. Decision 6 says what happens to
  the other documents of the case.
- **Save** is the main action in the page header. It saves the text.
- **Apply** shows only when a value is changed and is not in the document. It is in one
  message below the header, with **Discard**. It applies both panels as one revision.
  If staff save the text before they apply, the page says that the details are not in the
  document. If a value is refused, the page names the field and the panel, and opens that
  panel. If staff close a panel, its unsaved values stay.
- The document list has a group for each case, and one for documents without a case. Staff
  can also see one list without groups. A search opens each group that has a result.
- The document list says how many required values are missing, or **Fields filled in**.
  It never says that a document is complete. Reason: Draft cannot check what staff write.
- The page fits the width of the window when it opens, if the editor can do this.
- After Apply, the editor opens the new revision. **Known limit:** this clears the
  Undo history and the cursor position. Updates while staff type are not in the
  first release.

### 10. What the browser can store

The browser stores **no client data**. This includes document text, party names,
file names, recent-file lists, draft IDs and proceeding IDs. None of these can be
in `localStorage`, `sessionStorage`, IndexedDB, a cache, a URL or a log.

The editor can store display preferences and its bundled fonts. The current
editor also stores recent file names and a Normal template in the browser. The
Draft build must turn off both before real data is used.

Unsaved work is only in the open tab. If the session ends or the network stops,
the page says that the work is not saved. The same person can sign in again and
save it. A second person cannot see it. If the tab closes, unsaved work is lost.

### 11. Sign and Share

- Share receives an unsent draft only. Its own review step applies.
- The first release has no hand-off to Sign. Staff can download the PDF and upload
  it to Sign themselves, where the Sign review step applies.
- Draft does not check what staff upload to Sign. This includes an affidavit.
- A later release can add the hand-off. It must refuse each document whose recorded
  layout has a jurat.

### 12. Research

- CanLII is the first research source, through its approved plugin. LegalX
  research with staff sign-in comes later.
- Research sends only the words that staff type in the research box.
- Text enters the document only when staff choose Insert.
- Research is optional. Its absence does not block document preparation.

### 13. Release image

- Add one fixed image role, `draft`, after `plugins` in release schema 4. Schema
  4 is approved in ADR 0015 but not implemented.
- If a schema 4 release is distributed first, use a new schema version. Do not
  change a distributed role list.
- Every stack includes the image. The service has no host port, and it follows
  the container rules in ADR 0015.

## Threats

| Threat | Control | Remaining risk |
|---|---|---|
| Stolen staff device | No client data in browser storage. Auth ends the session. | An open tab shows its document until the session locks. Downloaded files are outside Draft. |
| Shared computer | A different person gets none of the earlier work. Sign-out clears the page. | Downloaded files stay on the computer. |
| Second tab or device | Each save needs the current revision. | Staff must combine the two versions by hand. |
| Malicious Word file | Type, size, expansion, macro and file count checks in the separate service. The editor runs in the browser sandbox. | A parser defect is possible. |
| Expired session | Every request is checked again. Work stays in the open tab. | Work is lost if the tab closes. |
| Lost encryption key | The key is in the encrypted firm backup. | Without a backup, drafts cannot be recovered. |
| Stolen server disk | Data is encrypted at rest. | The key is on the same server. Full control of the server gives access. |
| False app plugin | A Linchpin signature is required, and upload of an app plugin is refused. | Theft of the signing key. Keep it separate and rotate it. |
| Too much access through a link | A separate Draft link, a warning and an audit event. | The known risk in decision 5. |
| Apply damages staff text | Apply changes only tagged parts, refuses a damaged document and keeps the earlier version. | A library defect is possible. |
| False or changed content from LegalX | A signature with a separate key, a digest for each file, the contract rules, and no return to a lower release number. | Theft of the signing key. Keep it off the download server and rotate it with a Linchpin release. |
| Content download shows data about the firm | The request holds only the firm key, the release number and the contract version. A proxy permits one host. | LegalX knows that the firm uses Draft, and when its stack checks. |
| A real client document leaves the firm | A document with placeholders only, a check that a person must confirm before the upload, and a confirmation | Software can miss a detail, above all in a picture or in free words. |
| A false or changed template package | An Ed25519 signature, a digest and the contract rules, checked on the firm server | Theft of the signing key. |
| Firm wording at LawyerLabs | Delete after delivery, 24 hours at most. No outside AI provider. No person can open an upload through the service. No client values are sent | An administrator of the server can have technical access. |
| Wrong or old court form | A named official source, a version record and a visible form date. | Content can ship before a lawyer reviews it, and staff see no warning. Rules can change between releases. |

## Alternatives rejected

- **Use the `external_plugins` licence.** Rejected. The operator decided that a
  firm pays for Draft only if it chooses Draft.
- **Let firms upload app plugins.** Rejected. It puts unknown code on the staff
  origin.
- **Store drafts in `linchpin-app`.** Rejected for the reasons in decision 4.
- **Store drafts at Linchpin or LegalX.** Rejected. Client documents must stay in
  the firm's stack.
- **Read templates live from LegalX.** Rejected on 2026-12-29. Each new document would
  need LegalX, so an outage would stop work. A signed local copy also gives faster
  corrections.
- **Get templates with an MCP call.** Rejected. The service needs the same files each
  time, with a signature over all of them. An MCP call adds a session and gives no
  benefit here.
- **Keep the fixed copy in each release permanently.** Rejected on 2026-12-29. A firm
  gets a corrected form only when it installs a release, and the wording is in a public
  repository.
- **Keep one master Word file for each document.** Rejected. Each file repeats the
  heading and backsheet, so one correction needs many edits and many reviews.
- **Store layout in LegalX.** Rejected. LegalX holds text, and its other users do
  not need court layout.
- **Update fields while staff type.** Deferred. The editor has no command to set
  ordinary text in every field with the same tag.
- **Access by matter.** Deferred by the operator to a later release.
- **Start with a saved proceeding.** This was the first design. Rejected on 2026-12-29:
  staff went through five pages before the editor, and saw the same values three times.
- **Update every document when its case changes.** Rejected. A served or filed document
  must not change without a person who decides it.
- **Use only Word on the desktop.** Rejected. It leaves copies of client files on
  staff computers and does not reuse case details.
- **Use an HTML editor.** Rejected. Court documents need Word layout, numbering
  and fields, and the DOCX must stay the source.

## Consequences

- Linchpin owns an editor fork and must merge security fixes from its source.
- The stack gets one more container, key, audience and backup item.
- The licensing service must issue `draft` receipts. This needs separate approval.
- Existing `external_plugins` receipts and all other plugins do not change.
- The first visit downloads about 40 MB.
- A lawyer must review the affected content or layout again when a form or rule
  changes. One layout correction applies to every document.
- LegalX must publish, sign and withdraw content releases, and issue a key to each firm
  that uses Draft. This is work in LegalX and needs a separate approval.
- A new stack has no documents to offer until its first content release is installed.
- LegalX must store court content as ordered blocks. The current corpus must be
  extracted again from Word.

## Verification

Draft can receive real client data only after all of these pass:

1. Requests without a session, Draft access, ownership or a Draft link are
   refused, including direct requests. A Sign link alone is refused.
2. A `draft` receipt works without `external_plugins`, and the reverse is
   refused. An altered, expired or wrong-deployment receipt is refused.
3. After expiry, staff can still open, download and delete drafts.
4. A marker-text test finds no client data in browser storage, caches, URLs,
   logs, errors or audit events.
5. Opening and editing cause no request to another origin.
6. One case fills every document that staff link to it. A later change to it does not
   change another document until staff apply it there. The case panel never shows a
   document that the person cannot open.
7. Downloaded Word files open in Microsoft Word without a repair message, and
   the content matches.
8. A second-tab save, a full disk, a stopped service and a damaged file never
   show a false "saved" state.
9. An uploaded, altered or unsigned app plugin is refused.
10. Drafts, versions, proceedings and the key survive a restore on other
    hardware.
11. Every included content file has a matching digest, a named source and a form
    version date. Each recorded approval matches the exact content.
12. Apply changes only the layout parts, the named fields and the paragraphs that an
    answer or a staff choice decides. All staff text and its formatting stay the
    same. A damaged document is refused and not changed.
13. The full flow passes in Microsoft Edge on Windows with synthetic data.

Before staff use firm templates with real client data, the acceptance criteria of
[the spec](../../specs/draft-firm-templates.md) must also pass.

Before the Draft service gets content from LegalX, these must also pass:

14. A release with a wrong signature, a changed file, an unknown rule or a lower number is
    refused, and the earlier release stays complete.
15. With LegalX stopped, staff can create, apply and export a document.
16. After a new release, an earlier document still applies with its recorded version.
17. A captured request holds only the firm key, the release number and the contract version.

lawyerlabs/linchpin-ops#79 holds the detailed criteria. If the two differ, this
record governs until #79 is updated.
