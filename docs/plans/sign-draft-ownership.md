# Implementation plan: LinchpinSign local draft ownership

For [#133](https://github.com/lawyerlabs/linchpin-dev/issues/133) and [specification](../specs/sign-draft-ownership.md). Depends on #134 merging because it modifies `apps/sign` introduced by that PR.

## Dependency graph

```text
stable sidecar lock + model tests
        ↓
owned/blocked SignApp state + UI tests
        ↓
native two-process accessibility evidence + documentation
```

Tasks are sequential: UI must consume the lock contract; documentation records proven behavior only.

## Task list

GitHub issues are task tracker. This plan is the ordered index.

1. **[#135](https://github.com/lawyerlabs/linchpin-dev/issues/135) — Add stable local draft lock**
   - Scope: `apps/sign/src/preparation.rs`, `apps/sign/tests/it/main.rs`.
   - Acceptance: stable `<draft>.lock`; exclusive acquisition; `WouldBlock → Error::Locked`; no lock-file deletion; release by drop; synthetic lifecycle tests.
   - Verification: focused Sign format/test/clippy plus `git diff --check`.
   - Depends on: #134 merged.

2. **[#136](https://github.com/lawyerlabs/linchpin-dev/issues/136) — Block concurrent Sign draft UI**
   - Scope: `apps/sign/src/ui.rs` and narrow Sign tests.
   - Acceptance: acquire before draft existence check; second process blocked/non-editable; keyboard Try again; truthful live announcement; acquired retry re-enters explicit Resume/Discard; close/discard obey lock lifetime.
   - Verification: focused Sign tests/clippy plus two-app synthetic state test.
   - Depends on: #135.

3. **[#137](https://github.com/lawyerlabs/linchpin-dev/issues/137) — Verify local draft ownership end-to-end**
   - Scope: synthetic native evidence and existing Sign journey/status docs only.
   - Acceptance: two process evidence demonstrates block → owner exit → Try again → explicit Resume/Discard; screenshot and accessibility tree read together; docs state limitation/scope accurately.
   - Verification: full commands in spec plus recorded evidence paths.
   - Depends on: #136.

## Checkpoints

### After #135

- Lock behavior passes synthetic contention/release tests.
- No new dependency or lock cleanup policy.

### After #136

- Blocked state has no mutating path.
- Code review checks concurrency and close/discard lock lifetime.

### Complete

- Native evidence proves behavior.
- #133 acceptance can be reviewed; #118 closure decision can be revisited after #134 merge.

## Risks and mitigations

| Risk | Mitigation |
|---|---|
| Locking unsupported on a filesystem | Fail closed; show truthful blocked state; do not fall back to editable. |
| Atomic draft replacement invalidates a lock on JSON file | Lock stable sidecar, never JSON draft. |
| Crash leaves a sidecar path | Treat path as inert; OS lock release governs ownership. Never delete it. |
| UI accidentally mutates while blocked | Retain no `Preparation` in blocked state; test mutation/delete guards. |
| Network share semantics vary | Make no cross-machine promise; report unable-to-lock state. |
