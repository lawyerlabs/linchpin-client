# Release manifest v3 (T09a)

The firm-stack release envelope gains a schema-3 payload manifest. The configured
production path accepts schema 3 only; schemas 1 and 2 remain verifiable only through
the test/interop seam. `linchpin/contracts/firm-apps/firm-stack-v3.md` records the
delta.

## What changed

- `apps/firm-setup/src/release.rs`
  - `DOMAIN_V3 = "linchpin-release-v3\0"`; the manifest `schema` selects the domain
    (1/2/3), so v2 and v3 signatures do not cross-verify.
  - `Manifest` gains a signed `channel: Option<String>` and `payloads: Vec<Payload>`
    (new `Payload { role, sha256 }`). `valid()` maps schema 3 to the shared image role
    constant and adds `attachments_valid()`: schema 3 requires a valid channel and the
    exact ordered payload allowlist; schemas 1/2 must carry neither field.
  - `verify_envelope` is now the normal-root configured verifier: it enforces
    `MIN_SCHEMA = 3` and the compiled channel `stable` through a shared private
    `require_configured`. New `VerifyError::Channel` for a valid release on another
    channel. `verify_configured` (non-pilot) delegates to `verify_envelope`; the pilot
    build delegates to `verify_windows_pilot`.
  - `is_published_v2()` becomes the schema-aware `is_published()` (published and at
    least the build's accepted schema). `ROLES_V2` is renamed `IMAGE_ROLES`.
- Consumers updated to `is_published()` and the renamed variants: `prepare.rs`,
  `prepare/operation.rs`, `prepare/wslc.rs`, `deployment.rs`,
  `bin/linchpin-bootstrap.rs`; `prepare/outcome.rs` uses `IMAGE_ROLES`. `NotPublishedV2`
  is renamed `NotPublished`; the journal keeps the old wire value readable with
  `#[serde(alias = "NotPublishedV2")]`.
- Fixtures: `linchpin/contracts/firm-apps/fixtures/release-v3-fixture/main.go` generates
  `release-v3-envelope.json` (test seed only, schema 3, channel `stable`, the three
  payloads), with `release-v3-README.md`.
- Tests: v3 accept/domain-separation, channel accept/refuse, exact-ordered payload
  allowlist (missing/extra/unknown/duplicate/misordered/bad-digest), Go-fixture interop
  and deployment proposal; release-state monotonic revision under v3 and a recorded
  schema-2 state failing closed as `Corrupt`; the legacy journal class still
  deserializing. Prepare, operation, outcome and cutover tests use v3 published data.

## Checks run

`scripts/cargo-local.sh` (cargo 1.100.1), all passing:

- `test -p linchpin-firm-setup --locked`: 150 passed (default), 152 (`--features
  production`), 153 (`--features windows-pilot`).
- `clippy -p linchpin-firm-setup --all-targets --locked -- -D warnings`: clean for the
  same three feature sets.
- `fmt --all --check`: clean. `git diff --check`: clean.

## Open items and limits

- The embedded production keys (`release-20261218-b164cfbb`, recovery `recovery-20261218-82a1f218`) have signed no v3 release;
  production acceptance is unproven.
- The `windows-pilot` trust mode is unchanged: it keeps verifying its embedded
  schema-2 pilot fixture under the pilot key/domain only. The pilot private key is not
  in this repository, so no v3 pilot-signed fixture exists and the pilot positive
  coverage via the embedded key is the v2 fixture.
- Go authority interoperability is proven only by the synthetic generator, not by a
  production authority.
- `NotPublished` changes the serialized journal variant name; the `serde` alias keeps
  an existing journal readable. The product is fresh-install-only for this change.
