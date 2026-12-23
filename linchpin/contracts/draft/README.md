# Draft contract v1

This contract says which fields Draft has, which layout parts use them, and which LegalX content a
release can hold. [ADR 0026](../../../docs/adr/linchpin/0026-draft-app-plugin.md) gives the reasons.

**State:** The shipped release has no documents. The fixtures are synthetic and are not approved
wording. A lawyer has not approved the field list yet.

| File | Purpose |
|---|---|
| `contract-v1.json` | The only list of fields, document types and layout parts |
| `release/release.json` | The approved content in this Linchpin release |
| `release/templates/` | Exact copies of approved LegalX files, when there are any |
| `fixtures/` | Synthetic content, one proceeding, and values that must be refused |
| `ee/crates/draft-contract` | Reads these files and applies every rule below |

The form, the DOCX builder and Apply use the crate. They must not list fields again.

## Fields

- A **proceeding** holds the court, parties and lawyers. One saved proceeding fills every document type.
- Each document type adds only its own fields.
- `first_role` and `second_role` are worked out from the type of proceeding and the number of parties.
  Staff do not enter them.
- A document type can set its own `proceeding_type`. A statement of claim is always an action.
- The draft keeps its own copy of the values. A later change to the proceeding does not reach it.
- An incomplete draft can be saved. The crate returns the required fields that are missing. An empty
  field has empty text and never a sample.
- An invalid value is refused with a field name and a code. The value is not repeated.

| Type | Stored value | Text in the document |
|---|---|---|
| `text`, `lines` | Text | The same text |
| `date` | `2027-01-05` | January 5, 2027 |
| `time` | `16:30` | 4:30 p.m. |
| `choice` | The `id` of an option | The `text` of the option |
| `names` | List of names | A, B and C |
| `records` | List of rows | Layout parts only |

The format checks find typing mistakes. They do not prove that an email address or LSO number exists.

## Tags and locks

| Content | Tag | Word lock |
|---|---|---|
| Layout part | `part:<key>` | `sdtContentLocked` |
| Locked block | `fixed:<block>` | `sdtContentLocked` |
| Field in a layout part or locked block | `field:<key>` | `sdtContentLocked` |
| Field in a paragraph that staff can edit | `field:<key>` | `contentLocked` |
| Prompt | `prompt:<block>` | None |

- `<block>` is the block slug without the template slug and its hyphen.
- One field can occur many times. Each place has the same tag.
- `contentLocked` lets staff delete their own paragraph with the field in it.
- Word accepts 64 characters in a tag. A longer tag is refused.

## Layout parts

The closed list is `court_heading`, `body`, `signature_block`, `jurat` and `backsheet`. `body` is the
place for the content blocks. Content must name exactly the parts of its document type, in order.

- `by_hand` lists what people complete on paper: the document date, the jurat place and date, and all
  signatures. **Draft must leave these blank.**
- Do not change a published version of a part. Add a version. Existing drafts keep their own version.

## Blocks

One LegalX clause is one Word paragraph.

| Kind | Edit | Word content |
|---|---|---|
| `heading` | `locked` or `editable` | Heading, level 1 to 3, no number |
| `paragraph` | `editable` | Ordinary paragraph |
| `fixed` | `locked` | Prescribed wording |
| `staff_text` | `editable` | A placeholder control. It has no fields. |

- With `numbering: "paragraph"`, Word writes the number: level 1 is `1.`, level 2 is `(a)`, level 3 is
  `(i)`. A number in the text is refused.
- Without numbering, `level` is the indent, 0 to 3.
- **A prompt must not become document text.** The builder makes it a placeholder. Export must remove
  a prompt that staff did not replace. The builder and export tests must prove this.
- `required` blocks stay in the document. `default_included` blocks start in it.

## LegalX rules

The JSON shape is `court-template/v1`, which LegalX defines. Draft adds these rules:

1. Each blank is a field of that document type. The LegalX type is `date` for a date and `text` for
   everything else. `other_lawyers` cannot be a blank.
2. The court level is `onsc`.
3. An approved file has a form version date and an `https` source, also when the document has no form
   number.
4. No number in the file has a fraction, because the two digest writers can differ.

The fields in this contract decide what is required. The `label` and `required` values of a LegalX
blank do not change the form.

## Release

`Release::read` refuses the whole release if one entry fails. Each entry is:

```json
{
  "slug": "on-court-affidavit-general",
  "template_version": 1,
  "file_sha256": "<digest of the file>",
  "layout": {"court_heading": 1, "jurat": 1, "backsheet": 1},
  "offered": true,
  "approval": {"reviewer": "<name>", "date": "2027-01-05", "example_sha256": "<digest of the finished example>"}
}
```

To add approved content:

1. Copy the reviewed LegalX file to `release/templates/<slug>.v<version>.json`. Do not format it again.
2. Build one finished example with synthetic values. A lawyer approves that exact file.
3. Add the entry. Set `offered` to `false` on the earlier version, and keep its file.
4. Run `cargo test -p linchpin-draft-contract --locked`.

**Warning:** Do not remove an earlier version. Existing drafts need it for Apply.

LegalX records the approval inside each file: reviewer, date, version and content digest. Draft computes
the digest again. A separate LegalX manifest is not necessary.
