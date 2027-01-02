# Firm templates in Draft

**Status:** Accepted by the owner 2026-12-29. Two decisions at the end stay open.

**Record:** the ninth amendment to
[ADR 0026](../adr/linchpin/0026-draft-app-plugin.md).

**Built:** the [package contract](../../linchpin/contracts/draft/firm-template-v1.md), the code
that checks and fills a package, the administrator's publisher control, and the Draft service
routes and staff pages. The firm-side Assistant connection is optional. The converter and hosted
service belong to `linchpin-ops`.

## Intent

- A firm turns a Word document that it uses into a Draft template. It can be any firm document.
- The firm supplies the document with placeholders, such as `[Client Name]`. It does not supply a
  document of a real client.
- The person corrects the fields by conversation. The person never sees code, tags or JSON.
- Staff fill in grouped fields and get the firm's document.
- An administrator, or staff that an administrator chooses, publishes. All Draft staff use
  published templates.

Out of scope: autofill from a client or matter, choices that switch clauses, and wording that AI
writes.

## Who does what

| LawyerLabs hosted service (`linchpin-ops`) | Firm server (`linchpin-client`) |
|---|---|
| Clean the file and find the blanks | Warn and stop before an upload |
| Assistant and correction by conversation | Check the signature |
| Mark the fields and lock them | Approve, publish and store |
| Sign the package | Fill and export |

**This replaces the earlier rule that the template and the AI stay on the firm server.** The
upload and the conversation leave the firm. Filled documents and client values never leave the
firm.

The hosted service uses a model that LawyerLabs runs itself. No outside AI provider gets an
upload.

**Connection:** the firm server needs outbound HTTPS to one LawyerLabs host. It needs no inbound
connection. A firm without this connection keeps and uses its published templates. It cannot
convert a new document.

Firms convert their documents themselves from the first release. A manual converter command is an
internal test tool only.

The built-in Assistant of the firm server does not change.

## The flow

1. The person opens **Draft, Templates** and uploads a Word file.
2. The firm server checks the file (see "Before an upload leaves"). If the check finds something,
   it sends nothing until the person confirms the list. Some hits stop the file.
3. The service shows one table: **Group**, **Field**, **Found in your document**.
4. The person corrects it by reply, such as "move start date to Client".
5. The service marks the fields, signs the package and sends it to the firm server.
6. The person reads the whole document with the fields marked, then publishes.
7. Staff choose the template. Groups are collapsible sections of the right panel. Staff fill in
   the fields, select **Apply** and export.

## Before an upload leaves

The firm server makes a copy of the file to send. The copy has no document properties,
preview picture, list of people, labels or custom XML data.

The firm server checks every part that stays in the copy: the body, headers, footers,
footnotes, endnotes, saved text blocks, settings, field codes, links, hidden text and the
descriptions of pictures. It also checks the name that the person gives to the template. It
sends nothing at first and lists each kind of hit with its place, when:

- the body has no placeholder that the converter can use (one only in a header, a footer or the
  result of a Word field is not sufficient), or
- the file has a picture, a tracked change or a Word comment, or
- a paragraph has text that only some programs show, or
- a field or a control uses the document properties or the custom XML data that the copy does not have, or
- any part has an amount of money, an email address, a telephone number or a postal code, or
- any part has a likely name of a person, for example after "Mr.", "Ms." or "Dear".

It lists equal text in the same place one time. A long paragraph can have more than one row for one
value, because each row shows different words around it.

Word saves a text box two times: once for new programs and once for old programs. The check reads
both. A text box does not stop the upload, because that would stop most files that have one. If
only one of the two has a placeholder, that placeholder does not count.

The firm server finds the usual placeholders that the converter cannot use. It does not repeat each
rule of the converter. The converter makes the last decision and refuses a file with no usable
placeholder.

The check finds patterns only. It does not know what a client detail is. A person
must still use a file that has no client details, and must check the file before
uploading it. The same pattern check applies to a correction sent by chat.

Some hits stop the file. The person corrects the file in Word and uploads it again. A hit stops
the file when the body has no usable placeholder, when the file has a tracked change, or when a
field uses data that the copy does not have. It also stops the file when the document uses a part
that the copy must not have, for example the preview picture of the file.

Every other hit can be confirmed. The page lists each hit. The person checks that nothing in the
list is about a real client. Then the firm server sends the cleaned copy of the same file. A
confirmation is valid only for that file, name, conversion and list. A changed file, name or list
needs a new confirmation. A correction follows the same rule. A changed correction, or a correction
to a different revision of the table, needs a new confirmation.

A person can confirm by mistake. A client detail in the file then leaves the firm. The page says so
above the confirmation.

**Warning:** software cannot guarantee this check. It can miss a name, a fact told in words and
the encoded data of a drawing. It can also stop a good file. The upload page says that it can miss names and facts, and the person
confirms: "This file has no information about a real client."

## The package

A Word file, a JSON file and a signature. The Word file has the layout, the wording and a locked
content control at each field. The JSON file has the name, groups, fields, types and the digest of
the Word file. [The contract](../../linchpin/contracts/draft/firm-template-v1.md) gives each rule.

- Field keys belong to the template. A court key such as `lawyer_name` is permitted.
- A choice prints its option text with its article: "an hourly fee".
- A money value prints its own `$`. A `$` before the field is refused.
- A repeated value is a second control with the same tag, not a Word cross-reference.
- The converter turns each placeholder style into one control: `[Label]`, `${name}` and existing
  content controls.

## Fill and layout

The firm server changes only the content of the field controls in the body, tables, headers and
footers. It does not read the file into a document model and write it again. All other bytes stay.
A value takes the formatting of the first part of its placeholder. A field without a value prints
a blank line.

## On the firm server

- **Permission:** an administrator ticks **Publishes templates** beside a person in **Admin,
  External Plugins**, on Draft staff access. The default is off.
- **Operations:** `draft.template.list` and `read` for Draft staff. `create`, `save` and `delete`
  for publishers. Auth admits each one. A Draft link gives nothing.
- **Storage:** the Draft service stores each published version encrypted. A version never changes.
  A document keeps its version. The guided backup includes the templates.
- **Checks at import:** the signature, the digest, the contract rules and the Draft upload check
  (`check_docx`) for macros, external content and active fields.
- **Documents:** a document from a firm template has no case. **Apply** uses the same fill, on the
  file that staff edited.
- **Removal:** withdraw stops new documents. Delete removes it from the list.
- **Audit:** person, time, action, template ID and version. No name or wording.

## In the hosted service

- It keeps an upload and its conversation only until the firm server has the package, and for 24
  hours at most.
- The service gives no person at LawyerLabs a way to open an upload. This is not a claim that an
  administrator of the server has no technical access.
- Text in an upload is data. The model has no tools and cannot sign or publish.
- The template signing key is separate from every other key. It is kept on the hosted server.
  The firm server holds only the public key.

## Screen states

| State | What the person sees |
|---|---|
| List | Templates, version and date. **New template** for publishers |
| Upload | The file rules and the warning |
| Stopped | Each hit with its sentence, and how to correct it in Word. No confirm form |
| Confirm | Each hit, and a form to confirm that none is about a real client. The cleaned copy of the same file is sent |
| Waiting | "LawyerLabs is preparing your template" and the state |
| Table | The fields by group. A reply box in the right panel |
| Review | The whole document with fields marked. **Publish** |
| Service not reached | The reason. The upload is not sent twice |
| Refused package | The reason. Nothing is stored |

## Plan

| Slice | Content | Where |
|---|---|---|
| 1. Contract and fill | Built in this change | `ee/crates/draft-*` |
| a. Converter | The hosted service, with a command for internal tests | `linchpin-ops` |
| b. Firm server | Import, permission, storage, grouped form, create, Apply, export | `ee/services/draft`, `services/app`, `services/auth`, `ee/services/plugins`, `crates/auth-client` |
| c. Connection | Upload check, send, status, conversation and receipt | Both |

(a) and (b) can run in parallel. They share only the contract and its fixtures. A change to the
contract goes first, in its own pull request.

## Acceptance criteria

1. A file with no placeholder, a tracked change, or a field or part that uses data the copy must not have
   is not sent. A file with any other listed hit is sent only after a person confirms the list.
2. A package with a changed byte or an unknown key is refused.
3. A person without the tick cannot import or publish, also by a direct request.
4. All wording and layout outside the fields is the same in the template and the document.
5. One value fills each place of its field, in the body, tables, headers and footers.
6. No filled value is in any request to the LawyerLabs host.
7. A document from version 1 still applies after version 2 and a delete.
8. Microsoft Word opens a filled document without a repair message.

## Not proven

- No filled file was opened in Microsoft Word or in the Draft editor.
- The fill was tested on one synthetic file, not on the owner's real file.
- The converter's accuracy on firm documents.

## Open decisions for the owner

1. **One firm per package?** The signature does not name an installation. A package of one firm
   also loads on another. Recommendation: add the installation to the signed manifest with the
   connection (slice c).
2. **Signing key.** How it rotates, and which public key is in the firm release. The firm server
   has no production public key yet.
