# linchpin-libs pin moved to e82467c

All `lawyerlabs/linchpin-libs` crates moved from `e796e6f` to
`e82467c5415d98b63b6d7efa1feee28dbb06424c`, the `main` merge of
linchpin-libs PR #53. No Client code changed.

What changes for `convert-cli`:

- With `--ocr`, it also reads pictures in typed PDF pages and in Word files.
  A page with such text has `ocr` provenance, so the "approximate" note shows.
- Deleted text in a Word file with tracked changes is left out and reported.
- A PDF that needs a password gives an error that says so.

`linchpin-llm-openai` adds verified HTTPS endpoints and removes
`with_non_loopback_allowed`. Client does not call either one: the assistant
uses the loopback constructor, which keeps its rules.

There is still no browser workflow for conversion.
