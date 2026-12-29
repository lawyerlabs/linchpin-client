# Firm templates in Draft

**Status:** Proposed. Not approved. Not built. Last updated 2026-12-29.

**Record:** the proposed ninth amendment to
[ADR 0026](../adr/linchpin/0026-draft-app-plugin.md).

**Basis:** the code on `dev` at `72f75f06`. It was read, not run. "Exists" means that the code
has it. "Proposed" means that it does not.

## Intent

- A firm turns a Word document that it already uses into a Draft template, through a
  conversation with the Assistant. It can be any firm document.
- An administrator, or staff that an administrator chooses, makes and publishes templates.
  All staff with Draft access can use a published template.
- Today, staff copy the document of an old client and change it by hand.
- The person never sees code, tags or JSON. Staff fill in grouped fields and get a correct
  document with no details of an old client.
- The template and the AI stay on the firm server. The Assistant proposes. It does not change
  the wording of the firm. A person approves before anything is published.
- Out of scope: autofill from a client or matter, choices that switch clauses, and wording
  that AI writes.

## The flow

1. The person opens **Draft, Templates** and uploads a Word file.
2. Draft checks the file. It refuses what it cannot clean and says what to change in Word.
3. The Assistant reads the text. Draft shows one table: **Group**, **Field**, **Found in your
   document**.
4. The person corrects it by reply, such as "move start date to Client" or "add the lawyer
   name". Draft shows the changed table and marks the changed rows.
5. The person reads the whole template with the fields marked, confirms two checks and
   publishes.
6. Staff choose the template. The editor opens. The groups are sections that open and close in
   the right panel. Staff fill in the fields and select **Apply**.

A group is a section of the panel. It is not a list to choose from.

## Design

### The Word file is the master

ADR 0026 rejects one master Word file for each court document, because each file repeats the
heading and backsheet. That reason mostly does not apply here:

- The firm owns its layout. Linchpin does not maintain or approve it.
- A firm template needs no shared court part.

One cost stays. A firm that changes its letterhead must upload each template again. Word has
the same cost today.

The master is a **cleaned copy** of the upload, not the uploaded bytes. Draft reads the file
with `craft-docx`, makes a new document with only the items on an allowed list, adds a content
control for each field and writes it with `craft-docx`. Reasons:

- `craft-docx` keeps source markup and parts that it does not model, so that an ordinary save
  loses nothing. A template must not keep what nobody can see.
- The editor uses the same library (ADR 0026 decision 8).
- ADR 0026 decision 8 forbids a second DOCX writer.

**Known limit:** the cleaned copy can look different from the upload. Slice 0 measures this.
If the difference is too large, review this design before other work.

Each field is an inline control with the tag `field:<key>` and the lock `contentLocked`. Staff
cannot type in the value. They can edit the wording and delete their own paragraph. The server
makes each key, such as `f001`. A key never comes from document text, because it is in the file.

### Places in a Word file

| Place | First version |
|---|---|
| Body and table cells | Fields |
| Headers and footers | Fields |
| Text boxes, footnotes, endnotes | Text stays. No fields. A known value here blocks publishing |
| Comments | Removed. The page says how many |
| Tracked changes | Upload refused: "Accept or reject all changes in Word" |
| Hidden text | Upload refused, with the paragraph |
| Title, author and other properties, custom properties, custom XML, people list, document variables, building blocks, sources, thumbnail | Not copied |
| Links | Target removed, words stay. The page lists them |
| Alternative text of a picture | Cleared |
| Bookmarks | Only those that a cross-reference uses, with new names |
| Pictures | Kept. The person checks each one and can remove it |
| Word fields | Page numbers, cross-references and tables of contents stay. Others are refused by name |
| Macros, embedded objects, charts, SmartArt | Refused |

The upload check that exists (`check_docx` in
[`docx.rs`](../../ee/services/draft/src/docx.rs)) also refuses some ordinary firm files:

- an external link to an attached Word template or a mail merge source
- a mail merge
- a picture type that it does not know, such as EMF or WMF

The page must name each one and say how to fix it in Word. Draft does not relax the check.

### Repeated and split values

- A field matches **exact text in one paragraph**. Word splits a paragraph into runs. The match
  uses the text of the whole paragraph, so a split value is found.
- A match starts and ends at a word boundary. Longer values match first. Two fields cannot
  overlap.
- One field can be in many places. The row shows the number of places. The person can open it,
  see each sentence and remove a place.
- A new field takes the formatting of the first character of the match. The preview shows this.
- Different text makes a different field: "John Smith", "Mr. Smith" and "Smith's" are three.
  Text that differs only in capitals can be one field. That place then uses Word's all-capitals
  format, so staff type the name once.
- A value cannot cross a paragraph or a table cell. Each line of such an address is one field.
- A `date` or `money` field prints in the Draft format. The row shows "Will print as". The
  person chooses the type `text` to keep the typed form.
- A field without a value prints a blank line. It never prints the old value.

### Removing old client details

Draft finds them in four ways:

1. The Assistant proposes fields.
2. Fixed patterns propose email addresses, telephone numbers, postal codes, dates, amounts,
   blanks such as `____` and text in square brackets. This works without AI.
3. The person adds a field with the exact text.
4. **Leftover check.** Before publishing, Draft searches the whole cleaned copy for each found
   value and each word of a name, without regard to capitals. It also searches field labels,
   group names, the template name and style names. Each hit is shown. The person fixes it or
   keeps it.

**Software cannot guarantee that no client detail remains.** It can miss a name that nobody
listed, a pronoun, a fact told in words ("the unit above the pharmacy"), and anything inside a
picture, such as a signature or a scanned letterhead.

The human check covers this. **Publish** stays off until the person has seen the whole text,
with each field shown by its name, and ticks:

- "I read the whole document. No detail of a client remains."
- "I looked at each picture."

The page says that the person is responsible for this check.

### The upload and the sample values

- The upload and the table are one **pending template**. The Draft service stores it encrypted.
  Only the person who uploaded it can read it. No link and no other template maker can.
- Draft deletes it at publish, at cancel and after 24 hours. It keeps no original.
- "Found in your document" shows only on the pending page. No published template holds a sample
  value.
- Found text is never in a URL, a log, an audit event or browser storage.
- A firm backup made while a template is pending holds it. The firm keeps its own original.

## What blocks this now

| Exists | Block | Smallest change (proposed) |
|---|---|---|
| `Template::read` accepts only `court_level` `onsc` and a court layout with a `body` part ([`template.rs`](../../ee/crates/draft-contract/src/template.rs)) | A firm document has no court | Do not widen `court-template/v1`. Add a small `firm-template/v1` type: name, groups and fields. Court files do not change |
| `is_slug` requires `on-court-`. `Template::approved` and `Release::read` require a form date and an `https` source | A firm has no official form | Not used for firm templates |
| `Release::embedded` compiles the content into the program ([`release.rs`](../../ee/crates/draft-contract/src/release.rs), [`build.rs`](../../ee/crates/draft-contract/build.rs)) | A firm cannot add content | A template store in the Draft service |
| The form uses the fields of the proceeding and of the template (`Contract::fields`) | The court and parties make no sense | A firm template has only its own fields. Reuse `FieldType`, `Field`, `Group` and the value checks in [`values.rs`](../../ee/crates/draft-contract/src/values.rs) |
| Limits: 300 characters for text, 600 and 6 lines for `lines` ([`contract-v1.json`](../../linchpin/contracts/draft/contract-v1.json)) | None for names and dates | Keep them. Add 100 fields and 20 groups for each template |
| One block is one paragraph; `build` writes a new file from blocks and layout parts ([`build.rs`](../../ee/crates/draft-document/src/build.rs)) | Cannot keep tables, headers or firm formatting | Do not use blocks. A new module in `draft-document` cleans, marks and fills the firm file |
| `apply` compares parts and blocks with a court template, and refuses a Draft tag outside the body ([`apply.rs`](../../ee/crates/draft-document/src/apply.rs)) | Fields in headers and footers | A field-only Apply: check each control in the body, headers and footers against the saved value, then write the new value. Reuse `set_fields_in_para` |
| `without_prompts` ([`export.rs`](../../ee/crates/draft-document/src/export.rs)) | None. A firm file has no prompt | None |
| `create_draft` accepts only `release.offered()` ([`store.rs`](../../ee/services/draft/src/store.rs)) | No firm template | Take the slug `firm-<id>` from the template store. Refuse a proceeding |
| Store folders are fixed in `STATE_DIRS`. A state with a key and a missing folder is refused | A new name in that list would refuse every installed state | Make `templates/` on first use, outside `STATE_DIRS` |
| Every Draft operation is checked against an owner ([`http.rs`](../../ee/services/draft/src/http.rs), [`admission.rs`](../../services/auth/src/store/admission.rs)) | A template belongs to the firm | See "Access" |
| `AuditKind` is `Draft` or `Proceeding` ([`audit.rs`](../../ee/services/draft/src/audit.rs)) | No template events | See "Access" |
| The app takes document names and fields from its own embedded release ([`draft.rs`](../../services/app/src/draft.rs)) | It does not know firm fields | The service sends the name and fields of a firm document in its replies |

### A document without a case or a court

1. **Create:** staff choose a published template. The service checks the values against its
   fields, copies the template file and writes a blank line in each empty field. The document
   records `firm-<id>`, the template version and no layout. Its values are its `details`. Its
   `proceeding` and `kept` are empty. No new record shape is needed.
2. **Save:** as today.
3. **Apply:** the field-only Apply uses the fields of the recorded version. It refuses a
   damaged control and changes nothing.
4. **Export:** as today.

The list title is the first filled text field of the first group, then the template name.
Slice 1 must test that an older release can still open and export such a document.

### Storage and versions

- `templates/<id>` holds sealed records and files, with the key that the service has now. Each
  publish writes a new version. A version never changes.
- A document keeps its version. A new version changes no document.
- Publish needs the current version number. A second maker gets a conflict.
- The guided backup copies the whole Draft state folder, so it includes templates. A restore
  test must prove this.

### Access

**Grant (proposed).** An administrator ticks **Makes templates** beside a person in **Admin,
External Plugins**, on Draft staff access. The default is off, also for an administrator. The
plugin service stores it with the access grant and audits the change. Its Draft access reply
gains `templates`. The Draft service rejects unknown members of that reply
([`access.rs`](../../ee/services/draft/src/access.rs)), so both services change in one release.

**Operations (proposed).**

| Operation | Who | Does |
|---|---|---|
| `draft.template.list`, `read` | Staff with Draft access | See published templates |
| `draft.template.create` | Template makers | Upload, change the table, publish |
| `draft.template.save` | Template makers | Publish a new version |
| `draft.template.delete` | Template makers | Withdraw, delete, recover |

Auth admits each one with the caller as owner, so a Draft link gives nothing. The Draft service
then checks `templates`. A template has no owner. It records who published it. A document from a
template has an owner, as today.

A pending template is private to its uploader. `read` of a published template gives its fields,
not its file.

**Changes to a template.**

- **Edit:** rename, move or retype a field. This publishes a new version.
- **New version:** to change wording, upload a new Word file. Draft keeps the key, label and
  group of each field whose label the person keeps.
- **Withdraw:** no new documents. Existing documents still work.
- **Delete:** as withdraw, and it leaves the list. Recovery is possible for 30 days. Draft then
  removes each version that no document uses. The page says how many documents use it,
  because a client detail in a template is also in those documents.

**Licence.** Make, publish and create a document need an active `draft` receipt. Withdraw and
delete do not.

**Audit.** Person, time, action, template ID, version and result, for upload, publish, new
version, withdraw, delete, recover and purge. No name, label or text. Keep these events in
`templates/audit/`, so that an older release does not read an unknown kind.

## The Assistant

### What exists

- `POST /app/assistant/api/preflight` and `runs`
  ([`assistant.rs`](../../services/app/src/assistant.rs)). One question over two built-in
  **synthetic** sources. No file input, no history and no tools.
- A model client for a runtime on a literal loopback address. It sends the model, the messages
  and `stream`. It cannot require a JSON shape or set an output limit.
- A real run needs the `chat` module grant (ADR 0019).
- **Settings, Tools, AI** has an administrator test of the model.
- The [chat pilot](../progress/chat-pilot.md) (PR 401) is **isolated**. A script builds it into
  a copy of the repository, with shared libraries that are not on their `main`. It has an
  Assistant panel, in-memory threads and synthetic samples. It is not in any release.
- Linchpin includes no model runtime, and the firm stack configures no model.

### What this feature needs (proposed)

- **It does not depend on the chat pilot.** It needs a reply box in the Draft right panel, not
  a chat.
- **File input:** the upload form of Draft. The model never gets the file. It gets numbered
  paragraphs as text.
- **Model call:** `linchpin-app` asks the Draft service for the paragraphs, calls the model and
  sends the answer back. The Draft service validates it. The app keeps nothing after the
  request, and the Draft service gets no network access.
- **Output:** JSON only, read strictly.
  - First reading: a list of `find` (exact text), `label`, `group` and `type`.
  - A reply: a list of operations on row numbers: `add`, `remove`, `rename`, `move`, `retype`
    and `merge`. `add` has the same members as above.
- **Server checks:** `find` is exactly in the text. `type` is a known type. A label or group is
  safe, short text. Each other item is dropped, and the page says how many.
- **Sizes:** 10 MB file (exists). 256 KiB of text for each template. 32 KiB of text for each
  model call, in parts. A reply of 2,000 characters. 60 seconds for each call. 3 pending
  templates for each person. These are starting values.
- **State:** the pending table and its revision number. Each reply is one call with the current
  table and the reply. No transcript is kept. **Undo** restores the previous table.
- **Grants:** `draft`, the template maker tick and, for AI only, `chat`.
- **Deployment:** the runtime must be on a loopback address of the app. In the container stack,
  this needs a deployment design. It does not exist.

### Without AI

The same table has controls: **Add a field** (exact text, field, group), rename, move, type,
merge and remove. The fixed patterns give the first rows. These controls stay when AI is on.

| State | What the person sees |
|---|---|
| No model, or no `chat` grant | The reason. No reply box. The table and its controls work |
| Model busy, stopped or slow | "The Assistant did not answer." The table is unchanged |
| Answer is not valid JSON | The same. No second try by itself |
| Some suggestions do not match | The good rows, and "3 suggestions did not match your document" |
| A reply that Draft cannot do | "I did not change the table", and what it can change |
| Poor proposals | The person removes rows or starts with an empty table |

## Safety

### Prompt injection

The uploaded text is data. It can hold instructions to the model.

- The model has no tools, network or publish operation.
- It returns only items that the server checks. It cannot write wording.
- Only the reply of the person is a request to change the table.
- A person approves the table and the whole text.

What stays: text in the file can make the model miss a detail or give a bad label. The leftover
check and the human check cover this.

The model runtime gets client details. It is on the firm server. Its own logs are the
responsibility of the firm. The setup guide must say so.

### Malicious Word files

- `check_docx` runs first. The parser runs in a child process with memory, CPU and time limits,
  as Apply does ([`apply_child.rs`](../../ee/services/draft/src/apply_child.rs)).
- The cleaned copy passes `check_docx` again. A file that the reader cannot read fully is
  refused (`skipped_parts`, missing pictures).
- Text from the file is escaped in each page.

### Failure states

| Event | Result |
|---|---|
| File refused | The reason and the fix in Word. Nothing is stored |
| Pending template expired | "Upload the file again" |
| Second tab changed the table | Conflict. The page shows the newer table |
| Full disk or stopped service during publish | Not published, or "not confirmed". Never a false "Published" |
| Template withdrawn while staff choose it | Not created, with the reason |
| Damaged control at Apply | Nothing changes. The page names the field |
| Staff deleted every place of a field | Apply continues and warns |
| Licence expired | Templates can be withdrawn and deleted. Documents follow ADR 0026 decision 3 |

## Screen states (for DESIGN.md)

The table has three columns and the right panel is 296 px. **The table is in the workspace.**
The reply box and **Undo** are in the right panel. Forms work without scripts.

| State | Workspace | Right panel | Header action |
|---|---|---|---|
| List | Templates: name, version, published date | None | New template |
| Upload | File field and the rules for the file | None | Upload |
| Reading | "Reading your document" | None | Cancel |
| Table | One table, a section for each group. Each row opens to show its places | Assistant | Review |
| Review | Whole text with fields marked, pictures, leftover hits, two ticks. Panels read-only | Read-only | Publish |
| Published | Name, version, groups and fields, without sample values | None | Edit |
| Use | Editor | To finish, with a section for each group | Save |
| Empty | "No templates", and who can make one | None | New template, if permitted |
| Refused | The reason, beside the form. Typed values stay | | |

- **Phone:** one region at a time. Each table row is stacked: field, then found text, then the
  number of places. **Assistant** in the header opens the reply panel. After a reply, the panel
  closes and the table shows the changes.
- A changed row says **Changed** or **New**. Colour is not the only sign. A live region says how
  many rows changed.
- The rail shows **Templates** below Draft, only to template makers. Staff choose a published
  template on the new document screen, under **Firm templates**.
- Each control works with a keyboard. The editor canvas limit of ADR 0026 decision 9 applies to
  the use of a document, not to making a template.

## Keep open for autofill

- Each field has a key that does not change with its label, group or version.
- Each field has a type.
- The record can later take an optional meaning from a fixed list, such as the name of the
  client. A group or label is not a meaning. Do not add the list now.

## Slices

| Slice | Content | Needs |
|---|---|---|
| 0. Gate | Clean, mark and fill three synthetic firm files in `draft-document`: letter, retainer with a table and footer, agreement with numbering and cross-references. Compare in the editor and Microsoft Word | Nothing |
| 1. Without AI | Store, grant, upload, patterns, table controls, review, publish, create, Apply, export, withdraw, delete | 0 |
| 2. Assistant | First reading and replies | 1, a model runtime on the server, the `chat` grant |
| 3. New versions | New upload that keeps keys, edit, purge of unused versions | 1 |

Slice 0 is first, because the design depends on whether `craft-docx` keeps a firm document well
enough. Slice 1 is next. It has the permission, storage and removal of client details, and it
works without a model. Slice 2 changes only how the table is filled.

## Acceptance criteria

1. A person without the tick cannot upload, change or publish, also by a direct request.
2. A person with Draft access can create a document from a published template.
3. No one but the uploader can read a pending template, also with a Draft link.
4. After publish, a marker text of each sample value is in no part of the template file, record,
   audit log, app log or URL.
5. A file with markers in properties, custom XML, comments, alternative text, link targets and
   bookmark names gives a template without them.
6. A file with tracked changes, hidden text or macros is refused and nothing is stored.
7. A value split across runs, in a table cell, header and footer becomes one field. One Apply
   fills every place.
8. All wording outside the fields is the same in the upload, the template and the document.
9. A proposal whose text is not in the file changes nothing.
10. Without a model, a person can make and publish a template.
11. A document from version 1 still applies after version 2, a withdrawal and a delete.
12. Publish is refused without the two ticks, and with a known value in a text box or note.
13. A pending template is gone after 24 hours.
14. A restore on other hardware gives back the templates.
15. The page passes with a keyboard at desktop, tablet and phone widths.

## Test plan

No test was run for this spec.

- `draft-document`: clean, mark, fill and Apply with synthetic files, for criteria 5 to 8. Add
  each crash to the hostile-input sweep.
- `draft-contract`: field, group, key and value rules.
- `draft` service: access, conflict, expiry, audit, faults, withdraw, delete, restore and an
  existing state folder without `templates/`.
- Auth and plugin service: the new operations and the tick.
- App: pages with a recording fake model that returns good, wrong, extra, invalid and slow
  answers, and a file that holds instructions.
- Browser: the full flow at three widths.
- By hand: Microsoft Word opens the output without a repair message. A person compares layout.
- A real local model on synthetic documents. Record how many details it found and missed. Do
  not claim accuracy from the fake.

## Open decisions for the owner

1. **Does AI help need the Chat licence?** A firm can have Draft without Chat. Recommendation:
   yes. Keep the rule of ADR 0019. Making templates by hand needs only Draft.
2. **Which model runtime does the pilot use?** Linchpin ships none. Recommendation: install one
   on the pilot server by hand, and design it into the stack after slice 2 proves useful.
3. **Release the version without AI to staff?** Recommendation: yes. It already stops the copy
   of an old client document, and it shows where the Assistant must help.
4. **Must a second person approve a template?** Recommendation: no. One template maker reads and
   publishes. The administrator chooses makers with that in mind.
5. **How long to keep an unfinished upload?** It holds client details. Recommendation: 24 hours.
