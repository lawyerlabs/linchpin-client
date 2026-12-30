# Draft contract v1

This contract says which fields all documents share, which layout parts use them, and which LegalX
content a release can hold. [ADR 0026](../../../docs/adr/linchpin/0026-draft-app-plugin.md) gives the reasons.

**State:** `ee/crates/draft-contract/release/release.json` lists the shipped documents. No lawyer has approved their wording yet.
The fixtures are synthetic. A lawyer approved the shared field list on 2026-12-23 (lawyerlabs/linchpin-ops#82).

| File | Purpose |
|---|---|
| `contract-v1.json` | The only list of shared fields and layout parts |
| `ee/crates/draft-contract/release/release.json` | The content in this Linchpin release. `ee/LICENSE` applies |
| `ee/crates/draft-contract/release/templates/` | Exact copies of LegalX files. `ee/LICENSE` applies |
| `fixtures/` | Synthetic content, one proceeding, and values that must be refused |
| `ee/crates/draft-contract` | Reads these files and applies every rule below |

The form, the DOCX builder and Apply use the crate. They must not list fields again.

**No code or setting can name one kind of document.** One LegalX file is one document: its title,
wording, own fields and rules. A new document is a new file. A test checks the code for the names of
the fixture documents.

[`firm-template/v1`](firm-template-v1.md) is a separate contract for the templates of one firm
(accepted design).

## Fields

- A **proceeding** holds the court, parties and lawyers. One saved proceeding fills every document.
- A template adds its own fields in `metadata.inputs`. A key cannot be the key of a shared field.
- `metadata.shared` connects a template to the proceeding. `uses` lists the shared fields in its text or
  rules. `requires` lists shared fields that this document needs. `fixed` sets a shared choice.
- `first_role` and `second_role` are worked out from the type of proceeding and the number of parties.
  Staff do not enter them.
- The draft keeps its own copy of the values. A later change to the proceeding does not reach it.
- An invalid value is refused with a field name and a code. The value is not repeated.

| Type | Stored value | Text in the document |
|---|---|---|
| `text`, `lines` | Text | The same text |
| `date` | `2027-01-05` | January 5, 2027 |
| `time` | `16:30` | 4:30 p.m. |
| `number` | `"4.5"` | 4.5 |
| `money` | `"1250.50"` | $1,250.50 |
| `choice` | The `id` of an option | The `text` of the option, if it has one |
| `names` | List of names | A, B and C |
| `party` | `{"side": "first", "name": "A"}` | Plaintiff A |
| `party`, whole side | `{"side": "first"}` | Plaintiffs |
| `records` | List of rows | Layout parts only |

A party that is not in the proceeding any more counts as missing. `lawyer_for` and the `acts_for`
column of `other_lawyers` are `party` fields: they print after "Lawyer for the", and a stale
`acts_for` is missing at `other_lawyers.<row>.acts_for`. An absent `acts_for` is fine.

The format checks find typing mistakes. They do not prove that an email address or LSO number exists.
An LSO number is 4 to 8 digits and a capital letter (`12345A`), or `P` and 4 to 8 digits (`P12345`).

## What applies

`Contract::resolve` is the only place that decides this. It returns the blocks in the document, the
text of each field that applies, and the required fields that have no value.

1. A field in the text applies when a block in the document prints it.
2. Before staff answer a choice, a field also applies if every possible answer needs it.
3. A choice applies when its `applies_when` is met, or when it has none.
4. A choice that does not apply has no effect on other rules.
5. A field that does not apply is not shown, counted or printed. The draft keeps its value.

An incomplete draft can be saved. A required field without a value has empty text and never a sample.
An optional field of a template without a value prints a blank line.

**Warning:** Do not write the stored values into a document or an export. Use only the result of
`resolve`. The stored values can hold an answer that does not apply.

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
place for the content blocks. A template names its parts in document order. The backsheet is last, and
another part comes before it.

- `wording` is text of a part that follows a choice. The jurat has two: `oath` (SWORN or AFFIRMED) and
  `oath_method` (in person, or one of the two video conference texts of Form 4D). A template that names
  the part must define each choice with the same options.
- `by_hand` lists what people complete on paper: the document date, the names, places and date in the
  jurat, and all signatures. **Draft must leave these blank.**
- Do not change a published version of a part. Add a version. Existing drafts keep their own version.

## Blocks

One block is one Word paragraph. The order in the file is the order in the document.

| Kind | Word content |
|---|---|
| `heading` | Heading, level 1 to 3, no number |
| `paragraph` | Ordinary paragraph. With `locked`, staff cannot change it. |
| `prompt` | A placeholder control. It has no fields. |

| `include` | Result |
|---|---|
| `"always"` | In the document |
| `"suggested"` | Starts in the document. Staff can take it out. |
| `"optional"` | Starts out of the document. Staff can add it. |
| `{"when": {"<choice>": ["<option>"]}}` | The answers decide. The block must be locked. |

- With `numbered`, Word writes the number. A number in the text is refused.
- `metadata.numbering` is `document` (`1.`, `(a)`, `(i)`) or `section` (`(a)`, `(i)`, `(A)`, and again
  from `(a)` after each heading).
- **A prompt must not become document text.** The builder makes it a placeholder. Export must remove
  a prompt that staff did not replace. The builder and export tests must prove this.

## Apply

Apply changes only what Draft wrote:

- It builds the layout parts again and updates the named fields.
- It adds and removes the blocks that an answer or a staff choice changed. A new block goes beside its
  closest neighbour in the template, and joins the list there.
- It never removes a paragraph whose text or own formatting staff changed. A change to a style of the
  document is not a change to the paragraph. If a changed paragraph has a field that does not apply any more,
  Apply refuses the file with `field_not_used`.
- If staff select a block again and its formatted paragraph is still there, Apply does not add a second one.
- It refuses to remove a block with a comment or a tracked change.
- If an unlocked block has its text but lost the control of a field, Apply keeps the old value and
  continues. If that value changed, Apply returns the slug of the block and the key of the field, and the
  page shows a warning.
- It refuses locked wording with `block_changed` if its text or its field controls changed.

## LegalX rules

The JSON shape is `court-template/v1`, which LegalX defines. The first shape of that name, with
`clauses`, is refused. LegalX's checker also tests the wording, such as an instruction to staff in
printed text. Draft adds these rules:

1. The court level is `onsc`.
2. A file in a release has a version date and an `https` source. If the document has no official form,
   they are those of the rule: `form.number` is `null`, and the date is when the current text of the rule
   came into force. **Do not show it as the date of a form.**
3. No number in the file has a fraction, because the two digest writers can differ.

The digest covers the slug, the metadata without `review`, and the blocks. The library name, description
and matter type code can change without a new approval.

## Release

`Release::read` refuses the whole release if one entry fails. Each entry is as follows, here with an approval:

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

`approval` is absent until a lawyer approves the layout and one finished example. The file itself has
`review_status` `unreviewed` and no `review` until a lawyer approves the content. A file or entry that
claims an approval must have a complete one. The approval in the file must match its version and
content. An entry can have `approval` only if its file is approved.

To add content:

1. Copy the LegalX file to `ee/crates/draft-contract/release/templates/<slug>.v<version>.json`. Do not format it again.
2. Build one finished example with synthetic values and examine it. If a lawyer approves that exact
   file, record the approval.
3. Add the entry. Set `offered` to `false` on the earlier version, and keep its file.
4. Run `cargo test -p linchpin-draft-contract --locked`.

**Warning:** Do not remove an earlier version. Existing drafts need it for Apply.

LegalX records the approval inside each file: reviewer, date, version and content digest. Draft computes
the digest again. A separate LegalX manifest is not necessary.
