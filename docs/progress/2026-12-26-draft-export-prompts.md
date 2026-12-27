# Prompts do not leave Draft

For `linchpin-ops` #88. A prompt is an instruction to staff in a new document. Before this change, a
prompt that staff did not replace was in the downloaded file.

- **Word:** Download Word and Open Word in Share leave out each prompt that staff did not replace. The
  limited child process of Apply makes the file. Download Word of an earlier version does the same, and
  the audit log now records it as an export of that version.
- **PDF:** the editor leaves the prompts out of the PDF. This needs an editor bundle that has this
  function (`linchpinDocs` #4). An older bundle still prints them.
- **Paragraphs:** a paragraph that held only a prompt goes, with its number. Text that staff wrote stays.
- **Saved draft:** it does not change. The prompts are there when staff open it again.
- **Refusal:** if a prompt cannot be taken out, Draft makes no file. The page tells staff to replace or
  delete the prompt.

Tests export each shipped document with all prompts untouched, and examine each part of the Word file.
`scripts/test-draft-browser.py` examines the text of a Word file and a PDF. CI does not run that script.
