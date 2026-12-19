# T07a.1 — recipient-node Serve/Funnel acceptance policy

## What changed
- New `apps/firm-setup/src/prepare/recipient_policy.rs`: pure acceptance rules for a
  recipient node's `tailscale serve status --json` (`ipn.ServeConfig`).
  - `current_recipient_status_acceptable(status, host, port, target)` — safe to build
    on before changes: `null`/empty accepted; every present piece must be ours.
  - `configured_recipient_status_acceptable(status, host, port, target)` — fully
    configured after changes: exactly the one Funnel port, the one site route to
    `target`, and Funnel allowed for that site.
  - Funnel only on `{443, 8443, 10000}`; a present, non-empty unmodelled
    `Services`/`Foreground`, a foreign site, a stray key on the site entry or beside
    `Proxy`, a non-object route, or the staff route `/app/` all refuse.
- `apps/firm-setup/src/prepare.rs`: adds `#[cfg(any(windows, test))] pub(crate) mod
  recipient_policy;`.

## Why
Recipients reach Share through Tailscale Funnel on a separate recipient node (operator
decision #4). This slice adds only the pure acceptance rules so they are
Linux-unit-testable; the Windows Funnel wiring is a later slice.

## Evidence
- Lane: DeepSeek V4.1 Flash. Orally verified by the orchestrator; the lane agent's
  subagent stalled after writing the file (uncommitted), so the orchestrator ran the
  gate and repaired two test bugs (below).
- `fmt --all --check` clean; `clippy -p linchpin-firm-setup --all-targets` clean for
  default and `--features production`; `test -p linchpin-firm-setup --lib` default:
  **213 passed** (203 baseline + 10 new).
- Orchestrator fixes (in the same file, no production code changed):
  - `current`/`configured` test helpers pin `PORT=443`; the multi-port loops now call
    the functions directly with the loop's port. Without this the 8443/10000 cases
    were refused (checker looked for site `host:443`) — the lane's `test result` was
    `FAILED 212 passed; 1 failed`.
  - `refuses_ports_outside_the_funnel_set` now passes its port through, so the
    `FUNNEL_PORTS` guard itself is exercised (previously 80/444/8080 were refused for
    a different reason and the guard was untested).

## Limits
- `FUNNEL_PORTS` duplicates the set in `recipient.rs` (T07a.3). Unify once both land,
  with one module owning the constant.
- No caller yet; the Windows recipient-node orchestration is a later slice.
