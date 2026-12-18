# Share staff authentication (issue #284)

Adds delegated staff authentication for a Share user's own shares, on a private loopback
listener. Staff tokens use audience `linchpin:share:staff`. The public and management routes are
unchanged.

## What changed

- Optional `--staff-config FILE`. Unset: no staff routes. See `docs/operations/share.md` §1.1.
- Schema version 6: `devices.auth_device_id`, globally unique where set.
- Staff routes: `POST`/`GET /staff/v1/shares`, `DELETE /staff/v1/shares/{id}`, part upload and
  commit. Public device-token routes keep their behaviour.
- The staff caller is the Auth user's linked sender. Ownership and quota checks are shared with
  the device path.
- The Share device for an Auth device is created on first publish, inside the gated write after
  Auth allows it (create, part, commit or delete). Reads never create a device, so a fresh Auth
  device can list its sender's shares. Every route, reads included, refuses a disabled sender, a
  revoked Share device, and an Auth device linked to another sender. The device is named
  "Staff web".
- A configured staff listener that fails to start stops the service at startup. It does not run
  without the staff routes.
- Staff part upload and the public part upload share one bounded streaming helper, with the same
  size limit and idle timeout.
- Staff commit returns the wire `CommitResponse` (RFC 3339 `expires_at`) and validates the body
  with `CommitRequest::validate`. A replayed create returns 200, as on the device path.
- Operation names follow `linchpin/contracts/firm-apps/staff-operations.md` (`share.own.*`).

## Checks run

- `cargo fmt --all --check`: pass.
- `cargo clippy -p linchpin-share-server --all-targets -- -D warnings`: pass.
- `cargo test -p linchpin-share-server`: pass (88 unit, 93 integration).

Not run: `cargo xtask layers`, `cargo xtask wasm`, `cargo xtask assets`. The worktree has no
`xtask` package, so these commands do not exist here.

## Remaining risks

- The end-to-end staff path needs a live Auth admission service. Integration tests fail closed
  against an unreachable origin. Allow-path and denial HTTP tests run in-crate with a scripted
  admission client (`staff_shares::tests`).
- In-crate HTTP tests cover the allowed create, part, commit, list and delete sequence; a
  replayed create; cross-sender refusal; Auth denial at admission and effect; an identity change
  at effect and disclosure; revoked and disabled callers; and an oversized part. Quota limits on
  staff routes follow the device path by code reuse and have no staff-specific test.
