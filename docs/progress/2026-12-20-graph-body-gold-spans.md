# Synthetic graph body annotation spans

The pending synthetic body facts now identify a source email, a zero-based
MIME-part path, and a half-open byte range in the parser's decoded part contents
(UTF-8 for text). The evaluator
corpus test verifies each recorded quote against that range. The baseline
continues to leave body facts pending; the scorer does not yet verify body
predictions against these spans.

The matter-02 reply requests confirmation by a date; this distinct action is
now recorded separately from the earlier request to review the draft.

The quote check does not establish semantic support or participants. Several
participant labels appear inferred from correspondence rather than stated by
the cited text. Independent semantic annotation and review are required before
these fixtures can support qualification.

On Linux the detached evaluator passed formatting, Clippy with warnings denied,
and all 25 tests. This is not a model or firm qualification run.
