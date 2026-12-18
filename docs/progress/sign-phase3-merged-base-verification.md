# Sign Phase 3 on merged PR #200

2026-12-14. Rebased only the Phase 3 contact, service/client and evidence commits
onto `origin/linchpin-apps-dev` at `a9b4ab037` (merged PR #200). Preserved rollback
at `backup/sign-phase3-before-pr200-merged-rebase-20261214`. Removed the older
Phase 1–2 copies from the branch history. The sole conflict was NOTICE: retained
the existing preview notice once and added the submission dependency notice.
No Sign or signing-service source bytes changed during this rebase.

## Final checks on the merged base

The combined command completed successfully:

- `cargo fmt --all --check`.
- `cargo clippy -p linchpin-sign -p linchpin-workspace -p linchpin-admin --all-targets --locked -- -D warnings`.
- `cargo test -p linchpin-sign -p linchpin-workspace -p linchpin-admin --locked`:
  Sign 8 unit + 84 integration, Admin 9 integration, workspace 5 integration passed.
- `cargo check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked`.
- `cargo build -p linchpin-sign --examples --locked` completed afterward. SHA-256
  of both native_submit_probe and preview_probe exactly matches the binaries used
  for the seven native-v2 captures and required real-client tests. The unchanged
  source and exact artifact hashes allow reuse of that inspected evidence.
- `git diff --check origin/linchpin-apps-dev HEAD` passed.

Logs copied outside Git to
`~/.local/share/linchpin-evidence/sign-phase3-20261214/logs-v2/`:
`sign-phase3-post-pr200-rebase-gates.log`, `sign-phase3-post-pr200-probes.log`.
The earlier native-v2 PNG/tree/hash manifests and final service race proof remain
as recorded in `sign-phase3-native-submission-verified.md`. There is no claim of
new platform, provider, public deployment or whole-workspace CI qualification.

## Owner direction and next integration

The owner kept shared Auth with its current owner. Sign prepares its later
adoption through `linchpin/contracts/sign/staff-authorization-requirements.md`;
there is no substitute identity service or production shared-token path.

For #122 the owner clarified that permanent documents belong in the
**firm-controlled instance**. The authoritative completed signed PDF and audit
record must return there; neither a sender-device download nor provider storage
alone is verified firm filing. This clarification selects the custody boundary,
not an on-disk deployment path, retention period, or completed implementation.
Documenso needs a copy to perform signing; provider-copy retention remains a
separate unresolved disposition. Preserve Signed — filing pending until both
artifacts are verified in the authorized firm instance.

Independent #203 operations work is isolated in `sign-203-operations` on
`feat/sign-203-state-ownership`: a reviewed Linux state-directory process lease,
with real-process normal-exit/SIGKILL proof. That prerequisite is not complete
backup/restore, stale-restore or deployment qualification. Nothing is pushed or
released by these local commits, and no issue is closed by inference.
