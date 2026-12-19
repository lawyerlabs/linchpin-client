# T04b — Tailscale device-health visibility (fail-closed)

Surfaces the Tailscale daemon's own health report so a device that reached a valid
identity but still carries a health-check problem (most importantly a TLS certificate
that cannot be provisioned) is **not accepted** by the Windows staff pilot. The
change is confined to `tailscale_auth.rs`, `tailscale_device.rs`, `prepare.rs` and the
launcher; nothing else in the pilot is touched.

## Mechanism

- `tailscale status --json` is `ipnstate.Status`. Its top-level `Health []string` field
  carries health-check problem strings; empty means healthy. Go marshals a nil slice as
  `null`, so the field may be **absent, `null`, or `[]`** when healthy.
- The private serde `Status` struct gained `#[serde(default, rename = "Health")] health:
  Option<Vec<String>>`, following the struct's existing rename pattern. `#[serde(default)]`
  maps absent → `None`; `null` → `None`; `[]` → `Some(empty)`.
- New `pub fn unhealthy(json: &[u8]) -> bool`: true **only** when the JSON parses and
  `Health` is `Some(non-empty)`. Absent, `null`, empty, oversized or malformed → `false`.
- **Opaque on purpose:** the health strings can name hosts or domains, so the flag is the
  only thing returned. No `Display`/`Debug`/error/recovery phrase ever quotes a health
  string. This mirrors `ApprovalLink`'s "do not log its input" contract.
- The two gates are independent: `authenticated_hostname` (identity) and `unhealthy`
  (health). Overall acceptance = valid hostname **AND** not unhealthy.

## Pilot integration (Windows-only)

- `tailscale_device::connect` obtains the accepted status, then, if it has a valid
  hostname but `unhealthy`, polls `status --json` again within the **existing** bound
  (`0..10`, 500 ms sleeps — the same bound the capture-retry loop uses) until a
  valid-and-healthy status appears. Transient cert fetching ("Fetching TLS certificate
  via ACME …") clears on its own during initial provisioning, and each poll also pays
  the `wslc exec` round trip, so the real bound is longer than 10 × 500 ms. Real ACME
  issuance can still exceed it: a first-provisioning run may stop with
  `PilotError::DeviceHealth` (a retryable `Recovery`) and pass on retry once the
  certificate is cached. This false-positive edge is accepted — refusing an unhealthy
  node is the point of the gate.
- `PilotError::DeviceHealth` is a unit variant gated `#[cfg(any(windows, test))]`,
  copied from `OwnerMail`/`Conflict`. Both exhaustive launcher matches gained a matching
  arm that returns `StepResult::Recovery` with a **static** phrase (the `SavedState`
  mechanism):

  > The firm device reports a health problem, such as a TLS certificate that cannot be
  > renewed. Check the device in your tailnet, then retry.

  Never the health contents. A `Recovery` (not `Failed`) result is deliberate: the
  operator can inspect the node in the tailnet and retry; nothing was left half-written.
- `DeviceHealth` is only ever produced by `connect` (a `Failed`/`Recovery` stage cannot
  consume it); the `run_stack` arm exists only because the match is exhaustive.

## Deviation from the spec's loop premise

The spec described the pre-approval loop as "retries `capture(&wslc, &status)` until
`authenticated_hostname(&bytes).is_some()`". The actual code does **not**: the `0..10`
loop retries only while `capture` *fails* and `break`s on the first successful capture;
hostname validity is then checked in the following `match`, which may request approval
and capture once more. A health gate placed inside that loop would miss the primary
case, because a fresh device reports `NeedsLogin` (no hostname) before approval and only
reports a valid hostname **after** approval, when the cert-fetch warning first appears.

The gate is therefore applied to the status actually accepted (after the match, via
shadowing `status_bytes`), reusing the same bound constants. The pre-approval loop is
byte-for-byte unchanged, and when the status is healthy the gate is skipped, so existing
behaviour is preserved exactly. This is the minimal edit that satisfies the stated
acceptance goal; it does not restructure the loop.

## Upstream evidence

- `ipnstate.Status.Health []string` is top-level in `status --json`, present since 2022,
  so it exists in the pinned sidecar v1.106.6; `prepare/tailscale.rs` pins that version.
- Cert-provisioning problems are "warnable" health checks: while no usable cached cert
  exists, the daemon fires e.g. `Fetching TLS certificate via ACME for: …`. When the cert
  is unusable, `Health` fires; an unhealthy node with a valid identity is now refused.

## Limitations

- **Async renewal failure of a still-valid cert is invisible here.** A background renewal
  that fails while the cached cert is still valid is only *logged* upstream, not surfaced
  in `Health`. This is a documented upstream limitation; the gap is not detectable from
  `status --json`. It is not treated as a health problem.
- **Safety net:** when such a cert finally becomes unusable, `Health` fires and this gate
  refuses the device — a delayed, not silent, failure.
- The health flag is a coarse gate: it refuses on *any* health string, not only cert
  ones. That is intentional fail-closed behaviour — the operator inspects the tailnet.

## UNPROVEN / gap

- **Real renewal-failure persistence** (that a problem stays in `Health` long enough to
  exhaust the bound) and **real restart behaviour** are covered only by the T11 Windows
  rehearsal.
- The `tailscale_device.rs` gate and both launcher arms are `#[cfg(windows)]` and were
  **not compiled or type-checked locally** (no MSVC linker); they are CI-proven only by
  this PR's `windows-installer.yml` runs (`release-signing.yml` also compiles them, but
  it runs only on `v*` tags — never on PRs).
- No health string was ever observed from a real daemon; the parser is exercised only on
  synthetic JSON literals below.

## Tests (Linux)

In `tailscale_auth.rs`'s tests module — synthetic JSON, relations not constants:

- `a_running_status_without_health_is_not_unhealthy` — no `Health` field: hostname still
  accepted, not unhealthy.
- `a_null_health_is_not_unhealthy` — `"Health":null`.
- `an_empty_health_is_not_unhealthy` — `"Health":[]`.
- `a_cert_fetch_warning_is_unhealthy_while_the_hostname_still_parses` — one ACME-warning
  string: `unhealthy` true **and** the hostname still parses (gates independent).
- `malformed_status_is_not_unhealthy_and_yields_no_hostname` — no panic; hostname `None`,
  not unhealthy.

## Checks run (Linux, `scripts/cargo-local.sh`, `--locked`)

- `fmt --all --check` — pass.
- `clippy -q -p linchpin-firm-setup --all-targets -- -D warnings` — pass (default,
  `production`, `windows-pilot`).
- `test -q -p linchpin-firm-setup --lib` — **203** default, **205** with `production`,
  0 failed. Baseline at the stacked commit was **198**/**200**; this lane adds **5** tests,
  all Linux-runnable.
