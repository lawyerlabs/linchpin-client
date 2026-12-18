# Firm setup Stage 4 — synthetic Serve/Funnel policy coverage

This bounded slice makes the existing Windows staff-stack Serve/Funnel checks
testable on Linux. It adds no network operation, credential path, feature or
protocol.

The two pure JSON acceptance predicates moved unchanged from
`prepare/staff_pilot.rs` into crate-private `prepare/serve_policy.rs`. The
Windows worker retains the same status reads, route mutation order, loopback
targets, host binding and fail-closed `PullError` results.

Eight synthetic tests now pin these rules:

- Empty, absent, partially configured and exactly configured current states are
  accepted only when every present route is recognized and exact.
- Non-object status, foreign or non-object Web sites, unexpected handler paths,
  wrong or absent proxy values, and missing/wrong configured routes fail.
- Any non-empty `AllowFunnel` object fails, including an entry whose value is
  `false`. This preserves the existing conservative behavior; it does not infer
  Tailscale's live wire semantics.

## Checks run

- `scripts/cargo-local.sh fmt --all -- --check`
- `scripts/cargo-local.sh test -p linchpin-firm-setup --locked`: 124 passed
- `scripts/cargo-local.sh test -p linchpin-firm-setup --locked --features
  windows-pilot`: 126 passed
- `scripts/cargo-local.sh clippy -p linchpin-firm-setup --all-targets --locked --
  -D warnings`
- `git diff --check`

Independent review returned APPROVE with no blocking finding and verified the
Windows call-site signatures by inspection.

## Not performed (no claim)

The pure predicates compile and run on Linux, but the `#[cfg(windows)]` caller
does not. No Windows build/type-check/run, WSLC/container execution, live
Tailscale Serve/Funnel status, staff/recipient route or UI accessibility check
occurred. The real `AllowFunnel` status shape and the conservative false-entry
policy require target-Windows operational qualification. These library tests
are not Stage 6 evidence.
