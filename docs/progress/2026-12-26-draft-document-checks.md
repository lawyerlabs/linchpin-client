# Draft: fields, documents and Apply

The proof for lawyerlabs/linchpin-ops#85 (3c). It adds to `2026-12-26-draft-end-to-end.md`, which
has the tests for criteria 4, 5, 9, 14, 26 and 28. All data is synthetic.

## New: a warning for an old value

Staff can remove the marker of a field in their own paragraph and keep the words. Then Apply cannot
change the value. Before, Apply said nothing about it.

- Apply now returns the paragraph and the field. The document is the same with or without the warning.
- The page lists each paragraph. The list stays until staff select **I checked the paragraphs**.
- Before Apply, the page tells staff to check names and dates in text that they wrote or changed.
- Known limits: there is no warning if staff also changed the words, and a later Apply does not find
  the paragraph again. If the answer to an Apply is lost, its warning is lost too.

Tests: `an_old_value_without_field_markers_is_reported`,
`a_kept_staff_paragraph_without_field_markers_keeps_its_old_text`,
`the_editor_calls_save_apply_and_report_a_conflict`, `browser: disconnected`. The browser part saves a
file without the marker, because a page cannot give the editor command that removes one.

## Other items of the gate

| Item | Test |
|---|---|
| Largest form, 50 parties a side, 50 other lawyers, right-to-left text, accents, markup, words of 300 characters without a space | `the_largest_form_of_each_document_is_built_and_applied`: all six types, through the store and the Apply program with its limits |
| The Draft editor opens each of the six documents and keeps every tag after a save | `browser: documents` compares each control and its text before and after the save |
| Unknown or extra fields are refused | `an_unknown_or_repeated_name_is_refused`, `the_editor_calls_save_apply_and_report_a_conflict` |

## Comparison with the official forms

On 2026-12-26 the text of one finished example of each type was compared with the form on
ontariocourtforms.on.ca. The five forms in use (4D, 14A, 14E, 18A, 37A) are the versions in force. A
factum has no official form.

- Each passage of prescribed text is in the example, or is an answer that this example did not select.
- The examples do not print the form number, the instructions in brackets or the version line.
- The example of Form 14A has no prompt for the facts that Rule 17 needs for service outside Ontario
  without a court order. Form 14E has the same instruction, and its example has no prompt for it.
  The lawyer decides this in
  lawyerlabs/linchpin-ops#98.
- **New versions start on August 1, 2027:** Forms 4A and 4B (general heading) and Form 37A (notice of
  motion). The heading is a layout part, so it needs a new layout version before that date.

This compared words, not appearance. A lawyer has not approved the content.

## Not tested here

- Microsoft Word: that each document opens without repair and keeps every tag after a save.
- The operator must confirm that the wording and order of the form suit daily use.
