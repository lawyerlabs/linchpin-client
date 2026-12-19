# T07a.2a — recipient Tailscale device connection

## What changed
`apps/firm-setup/src/prepare/tailscale_device.rs` (one file):
- Module doc now owns the staff **and** recipient devices.
- Factored the ~180-line staff create/resume flow into
  `fn connect_device(images, approval, state_file, container_suffix)`.
- `pub fn connect(...)` — unchanged signature; passes `("staff-device", "staff")`,
  so its only caller (`apps/firm-setup/src/bin/linchpin-bootstrap.rs` `run_device`)
  is unchanged and the effect is byte-identical.
- `pub fn connect_recipient(...)` — passes `("recipient-device", "recipient")`.

Only the two name literals are parameterised. Every fail-closed path is shared
verbatim: the lock + 1025-byte read cap, empty→create / resume parse, the
`SavedIdentity` pin, `inspect()` exact-match, approval + re-capture, the T04b
bounded health retry, and the first-run hostname persist.

## Why
Operator decision #4: the recipient Funnel lives on a **separate** Tailscale node,
never the staff node. This adds that second device's connection flow as one shared
implementation, so the recipient sidecar cannot drift from the staff one.

## Evidence
- Head-to-head on the identical spec: DeepSeek V4.1 Flash
  (`omnirouter/openrouter/deepseek/deepseek-v4.1-flash`) and Glimmer (`local/glimmer`)
  produced the **same** parameterisation (18+/4− vs 16+/3−) — a substantive tie; both
  branches green. Glimmer is promoted on the tie-break, with two doc fixes applied at
  integration (module doc; concise docs on the two `pub` entry points).
- `fmt --all --check` clean; `clippy -p linchpin-firm-setup --all-targets` clean for
  default and `--features production`; `test -p linchpin-firm-setup --lib`: 224 default,
  226 `--features production`.

## Limits / follow-up
- `tailscale_device` is `#[cfg(windows)]`: on Linux only `cargo fmt` sees this file, so
  the Linux clippy/test runs prove the rest of the crate, not this module. The CI
  "Production trust build gate" (Windows) is the first real compile of `connect_recipient`.
- No caller yet: the recipient call-site wiring (alongside the staff `run_device`
  caller) and the share `--recipient-listen` rebind / Funnel configuration are later
  T07a.2/T07a.3 slices, gated on the open Funnel-target-locality question.
  `connect_recipient` is `pub` in a `pub mod` (lib API), so it is not dead code; no
  `#[allow]` added.
- No test: the module has none today and the change is pure plumbing (wiring), which
  rule 27 says not to test.
