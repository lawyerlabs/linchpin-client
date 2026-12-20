# MIME text span resolution

The email adapter resolves a MIME text locator against a caller-supplied
message. It follows the root-relative part path, independently decodes the
original transfer-encoded bytes, and requires the decoded bytes to equal the
mail parser's part contents. Callers can obtain that exact text for extraction
or resolve a requested UTF-8 range against the same representation.
Ambiguous MIME headers, invalid text, malformed encodings and invalid ranges
return explicit errors. HTML, non-text parts and charsets other than UTF-8 or
US-ASCII are unsupported; quoted replies are not filtered by this helper.
Split charset/boundary parameters, whitespace inside base64 padding and
charset aliases such as `utf8` also abstain. Conservatively scanning raw
headers can reject quoted filenames containing `charset*` or `boundary*`.

This function does not establish file identity, verify a graph mention against
its source, infer events or establish semantic support. Those remain caller and
evaluator responsibilities. On Linux, formatting, 80 graph tests, 13 baseline
evaluator tests, and Clippy for both passed. Fixtures are synthetic strings
written for these tests or existing synthetic repository fixtures.
