# Firm network persistence — staff/recipient identity and restart-safe reconnection

This bounded slice keeps staff and recipient edge state separate by role, lets a
restart reuse state that already holds an identity (established outside this
candidate, which cannot enrol a node), and, on the Windows staff device only,
fails closed when a saved device reconnects to an unexpected tailnet or hostname.
It adds no live network operation, credential, provisioning command or
production value.

## Staff device (Windows, `prepare/tailscale_device.rs`)

`connect()` keeps its signature. Its saved record is now
`token\nimage\nid\n[hostname]\n`. On resume the optional fourth line is parsed
as a `SavedIdentity`; a missing line (an interrupted creation) is allowed and
re-recorded after re-authentication. When a saved hostname is present,
reconnection requires the live `status --json` result to authenticate exactly
that hostname, so a device that reappears on another tailnet or under another
node name fails closed as untrusted saved state (`PilotError::SavedState`)
rather than silently adopting it.

Migration window: a record written before this change has three lines and no
hostname. Its first resume adopts and persists the live hostname unpinned; the
pin applies from the next resume. A reachable but unauthenticated node (for
example `NeedsLogin`) still triggers the approval flow.

The expected identity is the device's own saved hostname. There is deliberately
no injected domain and no default, so no production value is hard-coded.

## Pure identity logic (`prepare/tailscale_auth.rs`, cross-platform)

The existing hostname validation was extracted into `fn valid_hostname`; the
new `SavedIdentity` wraps a normalized hostname with `parse`, `hostname` and
`accepts`. `accepts` is true only for a `Running` status whose validated DNS
name equals the saved one. Two Linux tests pin these rules:

- `saved_identity_locks_reconnection_to_the_same_tailnet_and_hostname`: the
  same host is accepted; another tailnet and another node in the same tailnet
  are refused; `NeedsLogin`, absent device and non-JSON are refused.
- `saved_identity_normalizes_valid_hosts_and_rejects_invalid_ones`: case is
  normalized; empty, suffix-only, trailing-junk, leading-dash, empty-label and
  path-bearing values are rejected.

## Firm edge role isolation (`deploy/firm/edge/main.go`)

The edge state directory is no longer required to be empty. On first use the
supervisor writes a private role marker (`.linchpin-role`) holding the mode; on
restart it requires that same marker, so a restart reuses state the directory
already holds. The marker is created with `O_EXCL` and fsynced, and a
non-regular marker (such as a symlink) is refused. A directory that already belongs to the other
role, or a non-empty directory with no marker, fails closed before either child
starts. Staff and recipient therefore never share persisted state. The
directory path (`/var/lib/tailscale`) is unchanged to match the deployment
mount. A new `TestPrepareStateRoleIsolation` covers same-role restart, other-role
refusal and unmarked-directory refusal.

The supervisor has no Tailscale CLI, so it performs no tailnet or hostname
check; that pin is enforced on the Windows staff device. The README now states
this and that restart is supported while onboarding, identity recovery, Serve
and Funnel are still not.

## Recipient relay boundary (`deploy/firm/recipient-relay/main_test.go`)

Staff-only surfaces were added to the existing allow-list negative cases —
`GET /`, `/login`, `/app/`, `/app/admin/onboarding`, `/health`, `/v1/shares`,
`/v1/shares/abc` — each asserted to return 404 with no upstream request, so the
recipient edge cannot reach staff routes.

## Checks run

- `GO111MODULE=off go test ./...` in `deploy/firm/edge`: ok
- `GOTOOLCHAIN=local go test ./...` in `deploy/firm/recipient-relay`: ok
- `scripts/cargo-local.sh test -p linchpin-firm-setup --locked`: 142 passed
- `scripts/cargo-local.sh clippy -p linchpin-firm-setup --all-targets --locked -- -D warnings`: clean
- `cargo fmt --all --check`: clean
- `git diff --check`: clean

## Not performed (no claim)

`tailscale_device.rs` is `#[cfg(windows)]` and did not compile on Linux. A
`--target x86_64-pc-windows-msvc` check could not run in this environment: the
`ring` build script needs an MSVC C toolchain (`lib.exe`) that is absent, and no
`x86_64-pc-windows-gnu` target or mingw/clang is installed. The Windows
reconnection path is therefore verified by inspection and by the Linux-tested
pure `SavedIdentity` logic, not by a Windows type-check or run. No WSLC or
container execution, live Tailscale status, Serve/Funnel route or end-to-end
firm network qualification occurred.
