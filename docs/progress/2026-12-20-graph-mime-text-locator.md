# MIME text evidence locator

The graph can represent a half-open UTF-8 byte range in a decoded email MIME
part. The locator refers to the email source and a root-relative MIME child
path; the quote length must match the range. Invalid or non-email locators are
rejected by both graph insertion and JSON loading. Timeline evidence labels and
anchors distinguish individual spans.

Graphs written by this version use schema version 2. The loader accepts and
upgrades version 1 graphs after validation, but version 1 cannot contain the new
locator. Older graph readers cannot read version 2; retain original version 1
files if rollback is needed. The locator does not itself reopen source bytes or
establish semantic support. Charset handling, source-byte verification and the
model body extraction path remain separate work.

On Linux, workspace formatting, 78 graph tests, 13 detached evaluator tests,
and Clippy for both targets passed. The evaluator here is the baseline from
PR #90, not the separate source-verification branch.
