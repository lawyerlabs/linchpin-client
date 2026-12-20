# Raw body candidate diagnostics

The evaluator can score raw body-event candidate occurrences without inserting
them into the graph. Each occurrence requires a distinct ID, so identical
model outputs remain separate predictions and cannot disappear through graph
deduplication. The existing graph-event entry point delegates to the same
scorer. The caller must provide every occurrence and a graph containing its
source references. Dangling sources or anchors and IDs colliding with graph
events return errors. Unverifiable matched evidence suppresses date accuracy.

On Linux, all 36 combined evaluator tests, formatting and Clippy passed. The
report remains diagnostic: it cannot establish semantic support, participant
correctness, network isolation or qualification, and no model corpus run is
wired here.
