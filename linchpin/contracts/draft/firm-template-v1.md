# `firm-template/v1`

A template of one firm. [ADR 0026](../../../docs/adr/linchpin/0026-draft-app-plugin.md) accepts it;
[the spec](../../../docs/specs/draft-firm-templates.md) gives the flow. The converter in
`linchpin-ops` writes a package. The firm server reads it. Court templates (`court-template/v1`)
are a different type, and none of their rules change.

## Package

| File | Content | Largest size |
|---|---|---|
| `template.docx` | The layout and wording, with a content control at each field | 10 MiB |
| `template.json` | The manifest ([JSON Schema](firm-template-v1.schema.json)) | 256 KiB |
| `signature.json` | `{"key_id": "...", "signature": "..."}` | 4 KiB |

## Signature and digest

- `signature` is Ed25519, in base64url without padding.
- The signed bytes are `linchpin-firm-template/v1`, one line feed, then the exact bytes of
  `template.json`. Do not format the file again after signing.
- The reader holds the public keys that it trusts. It chooses one by `key_id`.
- `document.sha256` (lowercase hex) and `document.bytes` describe `template.docx`.

The reader checks in this order: sizes, signature, manifest, digest, Word file.

## Manifest

- `name`: the template name. `groups`: 1 to 20, each with a label and fields. 100 fields at most.
  Labels are 120 characters at most.
- A field has `key`, `label`, `help` (optional), `type`, `required` and the limits of its type.
- A key starts with a lowercase letter and has 2 to 50 of `a-z`, `0-9` and `_`. Keys are unique in
  one template. They are not the shared court keys, so `lawyer_name` is permitted.
- Value limits are those of `contract-v1.json`.
- A choice has 20 options at most. Each option has `id`, `label` and `text`. `text` is what prints,
  with the article that its sentence needs: `an hourly fee`.
- `party`, `records`, `applies_when` and `columns` are refused. An unknown member is refused.

| Type | Needs | Value | Prints |
|---|---|---|---|
| `text` | `max_chars` | Text | The same text |
| `lines` | `max_chars`, `max_lines` | Text | The same lines, with line breaks |
| `names` | `max_chars`, `max_items` | List of text | `A, B and C` |
| `date` | | `2027-01-05` | January 5, 2027 |
| `time` | | `16:30` | 4:30 p.m. |
| `number` | | `"4.5"` | 4.5 |
| `money` | | `"1250.50"` | $1,250.50 |
| `choice` | `options` | Option `id` | Option `text` |
| `email`, `phone` | Use `text` with `format` | Text | The same text |

A field without a value prints `____________________`.

## Word file

- Each field place is an inline content control with the tag `field:<key>` and the lock
  `contentLocked` or `sdtContentLocked`. One field can have many places.
- Controls can be in the body, tables, text boxes, headers and footers. A field control in another
  part, such as a footnote, is refused.
- The content is text runs only, with their bookmarks. A table, paragraph, picture, link, Word
  field, page break or other control inside a field control is refused.
- No tracked changes. No data binding or temporary control.
- A `lines` field in a plain text control needs `w:multiLine`.
- No `$` before a `money` field: the value prints its own.
- A `REF` field to a bookmark that holds a field, or that is inside one, is permitted only if it
  shows a number or a position: it has `\r`, `\n`, `\w` or `\p`. Such a field stays unchanged.
  Any other `REF` field to that bookmark is refused. Put a control with the same tag there.
- Each `field:` tag is in the manifest. Each field of the manifest has at least one control.
  Controls with other tags stay as they are.

The firm server also applies the Draft upload check (macros, external content, active fields)
before it stores a package.

## Fill

The reader replaces the content of each field control with one run. The run has the formatting of
the first run of the placeholder, without the placeholder style. It removes `w:showingPlcHdr`.
All other bytes of the part, and all other parts, stay the same.

## Fixtures

`fixtures/firm-template/` holds one synthetic package, its test public key and one set of values
with the expected text. All content is our own and invented. `make.py` there writes the files
again with a new test key. **A test key must never be a trusted key on a firm server.**

The code is in `ee/crates/draft-contract` (manifest and values) and `ee/crates/draft-document`
(Word file).

## Firm-local versions

Version numbers belong to Draft. They are assigned at publish time and stay outside the
signed manifest. A new template starts at version 1. A publisher can select its latest
visible published version as the predecessor of a replacement. The replacement gets a
new immutable ID and the next version number. Publication leaves withdrawal to the publisher.
Draft lists an unpublished package without a version.

Withdrawal removes a version from staff selection and stops new documents from it. A
publisher can delete a pending package or a withdrawn version from the template list.
Draft retains the sealed record and package while any document still refers to it, including
recoverable documents. Existing documents use the ID and version recorded when they were
created, including for their field form and Apply. Deleted versions leave the 200-template
quota. Draft can reclaim their packages and keep only the metadata necessary for a visible
predecessor or a retryable Assistant receipt.
