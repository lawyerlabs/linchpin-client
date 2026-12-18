# Install the development signing-adapter prototype

Historical single-firm development setup. For the current firm-mode implementation and qualification limits, see the [signing service README](../../services/signing/README.md#firm-mode-adr-0015-325).

## Task for the installing agent

Install the existing Go adapter as a local Linux user service. It sits between a
future native Sign client and the separately operated Documenso service. This is
not an instruction to install Documenso, expose an API remotely, connect the Rust
app, send an invitation or qualify production use.

Source is the private `lawyerlabs/linchpin-dev` repository. The reviewed Phase 2
service changes are local at commit `7404b5e1a` on `feat/sign-164-placement`.
The active checkout is `.worktrees/sign-164-placement/`; do not edit it or move
its branch. Use a separate checkout of that commit for installation/build work.
The commit may need to be transferred through the private repository if the
installation runs on another machine; do not publish or push it without authorization.

Read `services/signing/README.md` and its local `AGENTS.md` ancestry first.
The current executable is `services/signing/main.go`; its module is
`github.com/lawyerlabs/linchpin-dev/services/signing`, declaring Go 1.22.
No Rust build is required to build this service. Do not read provider implementation
source or change its edition/features.

## Current implementation and limits

- Listens only on `127.0.0.1:8092`, over HTTP. The address is fixed in `main.go`.
- Accepts a configured development caller bearer token; this is not staff authentication.
- Keeps provider credentials and team selection in the service process.
- Supports draft creation, verified package save/reopen and explicit distribution.
- Persists uncertain-send blocks in a private state directory. Never delete this
  directory during an upgrade, restart or uninstall, or clear a block to make a test pass.
- Has no health endpoint, durable accepted-result recovery, request idempotency,
  implemented monthly send allowance or production identity integration.
- The Rust app currently prepares locally and does not call this adapter. Installing
  the adapter will not enable Send in the app.
- A fake provider exists inside Go tests, not as a separately installable daemon.
  Tests run without real provider credentials. Startup makes no provider request;
  an authenticated draft/package/send request can contact the configured provider.

## Build and verify

From `services/signing/` in the separate source checkout:

```sh
go version
gofmt -l .
go vet ./...
go test -race -count=1 ./...
go build -trimpath -o /absolute/staging/path/linchpin-signing .
```

`gofmt -l .` must print no files. Inspect results rather than relying only on the
last command's exit status. Phase 2 vet/race checks passed locally against synthetic
stubs; repeat against the revision actually installed. A pre-existing PDF-host test
requires `LINCHPIN_PDF_HOST_BIN`; report its absent-binary skip rather than calling
PDFCraft integration verified. Preserve binary SHA-256 and installed revision.

## Configuration

Use a private environment file at `~/.config/linchpin-signing/service.env`, mode
0600, in a mode-0700 directory. Obtain secrets through the operator's approved
secret-management method; never put them in this document, Git, chat, process
arguments, screenshots or test logs. There are no built-in credential defaults.

| Variable | Required value |
| --- | --- |
| `SIGNING_CALLER_TOKEN` | Newly generated development caller bearer token; distinct from the provider token. Use a cryptographic random generator and write directly to protected storage. |
| `SIGNING_DOCUMENSO_BASE_URL` | Exact approved test-provider origin, without `/api/v2`, user info, query or fragment. HTTPS, or HTTP on a literal loopback IP. |
| `SIGNING_DOCUMENSO_TOKEN` | Approved raw API token for the dedicated synthetic test workspace, server-side only. |
| `SIGNING_DOCUMENSO_TEAM_ID` | Explicit positive numeric team ID matching that token/workspace. |
| `SIGNING_STATE_DIR` | Absolute path to private persistent state, for example the user's local state directory under `linchpin-signing`. |

Create the state directory with mode 0700, owned by the service user; retain state
files with mode 0600. Reuse existing service state when upgrading. If the provider
workspace/token pairing is unavailable or unapproved, install the binary/unit and
report configuration pending; do not invent credentials or point it at production.
Do not copy a token from another app or an earlier test exercise.

## Suggested user-service layout

Install the reviewed binary at `~/.local/libexec/linchpin-signing` (mode 0755).
Put this unit in `~/.config/systemd/user/linchpin-signing.service`:

```ini
[Unit]
Description=Linchpin development signing adapter

[Service]
Type=simple
ExecStart=%h/.local/libexec/linchpin-signing
EnvironmentFile=%h/.config/linchpin-signing/service.env
UMask=0077
NoNewPrivileges=true
PrivateTmp=true
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
```

After the protected configuration is complete, reload the user manager and start
this unit. Decide persistent enablement within the requested installation scope.
Do not add a reverse proxy, tunnel, public listener, container port mapping or TLS
termination for this prototype. Do not stop or replace a different process already
using port 8092; identify the conflict and report it.

## Non-mutating installation checks

1. Confirm the service process is running and the listener is exactly
   `127.0.0.1:8092`; inspect the user journal for startup/configuration errors.
2. Make an **unauthenticated** `GET /v1/drafts` on loopback. Expect HTTP 401 and
   `{"error":"unauthorized"}`. The handler rejects this before provider access.
   This checks local routing/auth rejection, not provider health or signing readiness.
3. Confirm environment/state permissions and installed binary hash/revision without
   printing environment contents. Keep the unit, binary and configuration paths in
   the report; redact credentials and signer/request identifiers.
4. Report separately: installed, configured, running, loopback-only, mock checks,
   provider compatibility not tested, Rust app not connected, real-user Send unavailable.

No authenticated provider-facing smoke request is part of this handoff. Any later
live qualification needs approval of the exact synthetic workspace/token/team pair
and verified mail capture/blocking first, including possible owner notifications on
draft creation. No client documents or real invitations.

## Rollback

Stop the unit, restore the previous binary/unit if replacing an installation, reload
the manager and restart only with its existing protected configuration. Preserve
all durable service state and uncertain-send markers. Report any format or state
load problem; do not erase state to obtain a successful startup.
