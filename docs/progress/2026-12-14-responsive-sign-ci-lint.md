# Responsive Sign CI lint correction

PR #217's initial Sign job stopped at Clippy: the expanded composition integration test exceeded the cognitive-complexity limit (26/25). Extracted the repeated Tab-to-button sequence into a test helper, retaining its 24-attempt bound and explicit real-focus assertion. Product behavior, lint configuration and every integration assertion remain unchanged.

Verification: Sign/shared-shell all-target Clippy with `-D warnings`, the full Sign/shared-shell suite with default parallel execution (87 tests), formatting and whitespace checks passed locally. CI on the updated commit remains the remote acceptance check. No new native captures were needed for this test-only refactor.
