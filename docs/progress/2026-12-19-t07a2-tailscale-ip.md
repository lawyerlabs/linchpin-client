# T07a.2 prerequisite — the node's own Tailscale IPv4

## What changed
- `apps/firm-setup/src/prepare/tailscale_auth.rs`: new pure
  `tailscale_ipv4(&[u8]) -> Option<std::net::Ipv4Addr>` and a `Device.ips`
  (`#[serde(rename = "TailscaleIPs", default)]`) field. It returns the first entry
  in `100.64.0.0/10` only when `BackendState == "Running"`, failing closed on
  oversized, non-JSON or `Self`-less input; IPv6, malformed and non-CGNAT entries
  are skipped.

## Why
T07a.2 builds the recipient node's local serve proxy target from the node's own
tailnet IPv4. Keeping the parse pure and network-free lets Linux unit tests pin it;
it mirrors the existing `authenticated_hostname` fail-closed style.

## Evidence
- Lane: Glimmer (`local/glimmer`), orchestrator-verified and independently reviewed
  (read-only pass reported all clean).
- `fmt --all --check` clean; `clippy -p linchpin-firm-setup --all-targets` clean for
  default and `--features production`; `test -p linchpin-firm-setup --lib` default:
  205 passed (203 baseline + 2 new).
- `windows-pilot` was not built (Linux-only lane, per spec).

## Limits
- `Device.dns_name` stays required, so a `Self` without `DNSName` still yields
  `None` — fail-closed and unchanged pre-existing behavior.
- The parser relies on std `Ipv4Addr::from_str` rejecting short/hex/octal forms
  (`127.1`, `0x7f…`); true for current stable, not separately pinned by a test.
