# Sign Phase 3: confirmed development submission and recovery

2026-12-14. Local service and native client implementation follows #119/#108/#79.
PR #200 is merged into `linchpin-apps-dev` at `a9b4ab037`; its exact-head Sign
retry passed. This fragment supersedes the failing WIP status in
`sign-phase3-rebase-verification.md`, not the remaining product gates.

## Behavior and review disposition

- Default Sign remains local and reads no signing credentials. Explicit
  `--development-signing` opts into a configured literal-loopback adapter.
  No embedded production token or real-user Send is introduced.
- Confirmation binds exact PDF/package bytes, recipient emails and configured
  destination to a durable request ID. The UI has a safe cancellation default,
  Craft modal focus handling and live announcements. Local save/review/cancel
  cause zero service/provider operations.
- A shared atomic dispatch permit prevents pending UI/worker clones from making
  more than one transport attempt. Restored intents only check status by GET.
  Correlation/block errors remain Unknown and cannot be cleared or resent.
- The service records intent before provider work and acceptance before success.
  Native and legacy paths share the deployment-wide five-acceptance UTC-month
  allowance. Acceptance confirmation time selects the month, as the owner chose.
  Native uncertain references also block legacy mutation/send paths.
- Independent GLM runtime review found a correlated pre-dispatch storage rejection
  was trapped as Unknown. The fix accepts only the fully bound rejection shape;
  generic unavailability, contradictory references and unknown block values remain
  blocked. Regression tests were observed red before the fix and green afterward.
  A final focused GLM review found no new blocking defects; it was a read-only
  inspection, not a substitute for runtime gates.
- Fixed kittest readiness by injecting Craft's existing unwatched SystemReader
  in tests. Native installation retains the real OS watcher. Fixed two parallel
  fixtures sharing a temporary directory. No test/frame limits or assertions
  were weakened.

## Verification before updating the integration base

- `cargo fmt --all --check`: passed.
- `cargo clippy -p linchpin-sign --all-targets --locked -- -D warnings`: passed.
- `cargo test -p linchpin-sign --locked`: 8 unit and 84 integration tests passed.
- `cargo check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked`:
  passed; both native examples rebuilt successfully.
- Broader Sign/workspace/Admin Clippy and tests passed earlier in this change;
  final Sign-only fixes were checked with the focused gates above.
- `go vet ./...`: passed. `go test -race -count=1 -timeout=90s ./...` with
  `LINCHPIN_SIGN_SUBMISSION_PROBE_REQUIRED=1` and the rebuilt Rust probe: passed.
  All five real-client cases ran, including pre-dispatch storage failure, lost
  accepted response, fresh-process recovery and unknown-outcome resend refusal.
- Seven actual native-window cases passed against the real Go handler/state and
  an original synthetic provider: confirmation light/dark/narrow, accepted
  light/dark and unknown light/dark across 1x/1.5x/2x. Every PNG and finalized
  accessibility tree was inspected. Confirmations retain Keep preparing focus
  and zero requests; accepted/unknown have disabled Send and no Retry/Clear.
- `git diff --check`: passed. Full workspace layers/assets/CI and other operating
  systems were not newly qualified by these focused checks.

Durable evidence (outside Git):
`~/.local/share/linchpin-evidence/sign-phase3-20261214/native-v2/` contains the
PNG/tree pairs, source/binary hashes and artifact hashes. `logs-v2/` beside it
contains final gates, red proof, native windows and independent review logs.
The earlier `native-v1` evidence remains preserved.

## Remaining boundaries

This is a development-only submission implementation. Qualified shared Auth
#180–186, Sign per-operation permission adoption, invitation/completion and
sender-only Requests, verified PDF/audit custody, actual provider qualification,
installation/backup/restore/rollback proof and pilot acceptance remain open in
`docs/plans/sign-deployable-stages.md`. Native uncertain-result operator
reconciliation and its allowance disposition are not implemented. Removing a
legacy sidecar marker does not clear the native journal. No live provider, email,
secrets, production deployment, public release, push, merge or issue closure is
part of this verification. Standalone Sign remains the scope; #105's PDFCraft
host gate stays open. Assumed-size placement retains the explicit notice.

The Auth dependency worktree was inspected read-only at `d1fe425eb` with unfinished
changes. Its foundation does not qualify Gate A or Gate B. The final review's
shorthand “#181/#182 complete” is not tracker acceptance: #181 remains open and
its owner security-parameter disposition is still required.
