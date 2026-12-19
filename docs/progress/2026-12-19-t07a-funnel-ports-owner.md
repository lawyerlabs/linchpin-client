# T07a — one owner for the recipient Funnel ports

## What changed
`apps/firm-setup/src/prepare/` (two files, no behaviour change):
- `recipient.rs`: `FUNNEL_PORTS` is now `pub(crate)` and the single owner of the
  Tailscale-Funnel public port set `{443, 8443, 10000}`; its comment states the
  fact and the ownership.
- `recipient_policy.rs`: the local `const FUNNEL_PORTS` is removed and replaced
  with `use super::recipient::FUNNEL_PORTS;`.

Both modules still call `FUNNEL_PORTS.contains(&port)` on the same set, so every
existing test and code path is unchanged.

## Why
T07a.1 (`recipient_policy`, PR #38) and T07a.3 (`recipient.rs`
`matches_recipient_node`, PR #37) landed as separate lanes and each defined its
own identical `const FUNNEL_PORTS: [u16; 3] = [443, 8443, 10000]`. The
recipient-URL port check and the serve-status policy must agree on the approved
Funnel ports; a single owner removes the chance they drift when the set changes.

`recipient.rs` is the owner because it is unconditional (the `recipient_policy`
module is `cfg(any(windows, test))`) and already validates a recipient URL's port
against this set.

## Evidence
- `cargo fmt --all --check` clean.
- `clippy -p linchpin-firm-setup --all-targets` clean (default and
  `--features production`).
- `test -p linchpin-firm-setup --lib`: 224 default, 226 `--features production`
  (unchanged from the `8aa39ec` base; no test added or removed).

## Limits
- The fixed operator phrase in `RecipientError::recovery` still spells the ports
  out ("443, 8443 or 10000"). It is a `&'static str` and cannot be derived from the
  array at compile time, so it stays a literal; the set itself has one owner.
