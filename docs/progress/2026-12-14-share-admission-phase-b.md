# Share admission Phase B — auth check client and binding config

Date: 2026-12-14  
Branch: feat/256-share-admission

## What landed

New module `services/share/src/admission.rs` (pub in `lib.rs`).

**Config** (`AdmissionConfig::new`): validates `auth_installation_id` (`lpa_` + 32 lowercase hex),
`product_installation_id` (`lps_` + 32 lowercase hex), HTTPS-only origin (host, root path, no
userinfo/query/fragment), PEM bundle path (optional — platform roots when absent), service
credential file path.

**Client** (`AdmissionClient`): reads credential at construction, never logs it. Builds a ureq 3
agent: no redirects, HTTPS-only, 2000 ms timeout, no proxy. Posts to
`<origin>/internal/v1/admission/check` with `Authorization: Bearer`, `Content-Type: application/json`,
body ≤ 4096 bytes. Fresh 32-hex `request_id` from getrandom per call. No retry.

**Decision enum**: `Allow(Identity)`, `Deny`, `Unavailable`. All transport/HTTP/JSON/validation
failures map to `Unavailable`. Allow/deny shapes validated per contract.

**Response validation**: `#[serde(deny_unknown_fields)]`, version 1, all echo fields, target
structural equality, `auth_installation_id` matches config; allow requires deny_reason null and
non-empty identity; deny requires non-null reason and all identity fields null.

**Dependencies added** to `services/share/Cargo.toml`: `ureq = "3.5"` (features: rustls,
platform-verifier — exact version from lockfile, same as auth-client) and `url = "2.5"` (already
in lockfile via auth-client).

## Checks run

- `cargo fmt --all --check` — OK
- `cargo clippy -p linchpin-share-server --all-targets -- -D warnings` — OK (no suppressed lints)
- `cargo test -p linchpin-share-server` — 59 passed, 0 failed

28 unit tests cover: ID validation (prefix, case, length), origin validation, config rejection,
allow/deny shapes, non-null deny_reason on allow, null deny_reason on deny, empty identity on allow,
non-null identity on deny, every echo mismatch (request_id, operation, phase, target), version
mismatch, auth_installation_id mismatch, unknown response field, oversized request body guard,
fresh request_id format.

## Not wired

Routes not touched. `AdmissionClient` and `Decision` are public for the route phase to consume.
