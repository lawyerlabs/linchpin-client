# T07a.3 — recipient URL ↔ recipient node consistency

## What changed
`apps/firm-setup/src/prepare/recipient.rs` (one file):
- `RecipientError::Mismatch` variant and its fixed `recovery()` phrase.
- private `FUNNEL_PORTS: [u16; 3] = [443, 8443, 10000]`.
- private `RecipientUrl::host_port() -> (&str, Option<u16>)`.
- `pub fn matches_recipient_node(url: &RecipientUrl, node_hostname: &str) -> Result<(), RecipientError>`:
  refuses unless the announced URL's host equals the recipient node's own host
  (case- and trailing-dot-insensitive) and its port (default 443) is an approved
  Funnel port.

## Why
T07a.3 wires the recipient edge Funnel on a separate node. Before it configures, it
must refuse an announced `LINCHPIN_RECIPIENT_URL` that names the wrong host or a
non-approved port (operator decision #4: firm-owned Funnel on a separate recipient
node, ports 443/8443/10000). Keeping the rule pure keeps it Linux-testable.

## Evidence
- Lane: Glimmer (`local/glimmer`), orchestrator-verified and independently reviewed
  (read-only pass reported all clean).
- `fmt --all --check` clean; `clippy -p linchpin-firm-setup --all-targets` clean for
  default and `--features production`; `test -p linchpin-firm-setup --lib` default:
  211 passed (209 base + 2 new).

## Limits / follow-up
- `FUNNEL_PORTS` currently duplicates the set in `recipient_policy.rs` (T07a.1 lane).
  Unify once both land, with `recipient.rs` as the owner.
- `matches_recipient_node` has no caller yet; the Windows Funnel wiring is a later slice.
- `host_port`'s unparseable-port fallback (treated as absent → 443) is unreachable for
  `RecipientUrl` values produced by `public_url`.
