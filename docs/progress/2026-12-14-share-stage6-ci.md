# Share stage 6 CI coverage

The Share workflow now triggers on the CLI, bridge, desktop app and shared native UI dependencies as well as core/service/viewer. Native Clippy and tests cover all six Share packages; the recipient module and core are separately compiled for WASM. MCP remains outside the default build and deployment gate by owner decision.

Runner cache initialization follows the already proposed fix in PR #193: runner context is resolved inside a step rather than the unsupported job-level environment. This Share-only CI commit is kept separate from product implementation and does not replace the pending Admin CI PR or claim that hosted CI ran.

Local product checks and browser/native acceptance are recorded separately. The workflow uses the existing pinned checkout action and local runner convention rather than changing the platform or runner policy.

Validation: actionlint passed against the Share workflow with the existing `local-ci` self-hosted label declared to the validator. This validates workflow syntax and expressions, not live runner availability. No hosted pipeline or release was dispatched.
