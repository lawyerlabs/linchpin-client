# Synthetic gold date chains

The evaluator resolves relative gold dates through unique body or header event
anchors regardless of annotation order. Duplicate labels, missing or empty anchors, cycles,
conflicting absolute and relative dates, and date overflow remain unresolved;
dependents of an unresolved anchor remain unresolved. Resolution is
iterative and checks each intermediate date.

The reverse-ordered chain regression failed before the fix. On Linux, all 28
detached evaluator tests, formatting and Clippy passed. This is synthetic
annotation handling, not a model qualification or semantic review.
