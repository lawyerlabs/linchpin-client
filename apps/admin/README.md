# Firm administration

This guide describes the native Admin console. Staff browser administration uses Auth pages for identity and linchpin-web for plan activation. See the [ADR index](../../docs/adr/linchpin/INDEX.md) for the PWA scope and firm setup direction.

Home for the shared firm administration console in the Sign/Share development
workspace. This records the owner-agreed navigation and responsibilities; the
first native workspace slice is registered as `linchpin-admin`.

## Navigation

Use task-based labels for the firm's administrators. Roles control access to
actions; they do not split the interface into separate role-labelled consoles.

| Navigation label | Tasks |
| --- | --- |
| People & access | Invite people, assign roles, remove access, and manage devices and sign-ins. |
| Signing setup | Connect the signing provider and choose the firm's authorized signing workspace. |
| Secure sharing | Manage who can share, file limits, and how long shared files remain available. |
| Email delivery | Configure outgoing email and explicitly send a test message. |
| Activity & audit | Review administrative changes and security events. |
| System & backups | Check service health, backup status, and recovery readiness. |
| Plan & usage | Inspect independently reported Sign and Share monthly usage, and activate a plan with a receipt. Needs firm sign-in and configured product routes; see [Plan & usage](#plan--usage). |

Use action labels such as **Invite a person**, **Disconnect a device**,
**Connect signing**, **Test email**, and **Check backups**. These are navigation
and wording decisions, not claims that those operations already exist.

Provide an initial **Set up your firm** checklist linking to these same tasks.
It must not introduce a second settings interface or duplicate configuration.
Plan & usage is available from the main navigation. The existing setup checklist
continues to point to the six setup destinations. Checklist completion must reflect verified configured state; an untested email
setting or unknown backup state must not appear successfully verified.

## Roles and authorization

Firm administrator, IT administrator and Staff are candidate role labels. Their
exact permissions and assignment rules remain to be specified. A person holding
multiple roles receives one coherent navigation menu for their allowed tasks.

Navigation visibility is not an authorization boundary. Every management request
must be authenticated and authorized by the responsible service, including
requests made through CLI or automation. Personal account settings and external
recipient journeys remain separate from firm administration.

## Ownership

- [Auth](../auth/README.md) establishes identity and manages its session/device
  responsibilities. It does not own every product's administration policy.
- Admin presents management tasks and calls authorized service APIs/commands.
  It does not directly edit other services' databases or bypass their checks.
- Sign, Share and operational components retain ownership of their configuration,
  secrets, validation and state-changing operations.
- Administrative presentation must not expose provider keys, session tokens,
  email codes, recipient decryption keys or document content in logs/audit views.
- A separate admin backend is not selected by this navigation decision. Reuse
  existing operations and add missing capabilities where their invariants belong.

## Implementation work

Before implementing a section, identify its actual service operations, permission
checks, accessible interaction and verification. Preserve repository-native UI,
theme, translation and automation requirements. Test destructive or externally
visible actions with synthetic fixtures and stubs until separately authorized.

Develop on scoped branches from `prepare/linchpin-client`; coordinate shared manifests,
contracts and CI with other agents. See the
[combined development guide](../../linchpin/docs/apps-development.md).

## Run the first workspace slice

From the workspace root, run `cargo run --locked -p linchpin-admin`. Enter
your firm's private HTTPS Auth origin and finish consent in the system browser.
A saved origin is prefilled, and an existing device session opens Admin only
after Auth verifies it. **Settings → Sign out** hides the workspace and asks
Auth to revoke the device. Admin rechecks the session periodically while open
and hides the workspace if it can no longer verify the session.

The native shared Auth client uses Linux Secret Service for protected storage.
Windows and macOS sign-in remain unavailable. The explicit fixture mode below
runs a synthetic workspace without firm credentials.
Use `cargo run --locked -p linchpin-admin -- --fixture recover` to exercise the
synthetic failure and Retry path. The `empty` and `denied` fixtures show those
separate outcomes. For headless output, append `service-availability` after the
fixture. Add `--retry` after `service-availability` to exercise explicit recovery, or run `cargo run --locked -p linchpin-admin -- service-availability`
to see the default unavailable result.

The native workspace has six task destinations and a setup checklist linking to
them. Checklist entries stay unverified. System & backups has the read-only
availability task. Fixture data stays in memory and no request reaches a firm
server. Outside Plan & usage, protected operations and backup checks remain unavailable. See the
[proposed availability contract](service-availability.md).

Under Activity & audit → AI activity, the same explicit fixtures exercise
loading, empty, denied and retry outcomes. The recovered fixture shows original
synthetic provider and workflow records authored for this workspace. The default
mode reports the task as unavailable until shared Auth and the AI service can
supply authorized records.

System & backups also links to the read-only AI model configuration task.
It displays the approved catalog, per-application model grants, and the
rewrite assignment with its connection status when an authorized reader
is supplied. The default app reports unavailable pending shared Auth.

See the [verification record](verification.md) for local checks and platform gates.

### Verify an isolated Share fixture

Run the synthetic check headlessly or in the native Unified workspace.

```sh
cargo run --locked -p linchpin-admin --example share_verification_fixture
cargo run --locked -p linchpin-admin --example share_verification_fixture -- --window
```

In the window, open **Secure sharing** and choose **Run synthetic Share check**.
The example starts a disposable Share service on literal loopback. It creates an
original text fixture in code, sends it with the Share client, opens the actual
recipient link with the Share recipient client, and checks the recovered bytes.
It does not launch a browser or verify a firm deployment. State and device
credentials stay in a temporary directory. The example takes no service origin,
prints no links or credentials, and reports backup and restore as unverified.
The regular Admin launch keeps the live verification operation unavailable.

### Rehearse adding signing

Launch `cargo run --locked -p linchpin-admin -- --fixture recover`.
From **Set up your firm**, open **Signing setup**, then choose
**Add signing**. Review the synthetic adapter and provider checks before
running them. Retry the invitation check after the simulated failure.
Changing prerequisites clears the earlier results.

For the same offline fixture in the terminal, run
`cargo run --locked -p linchpin-admin -- --fixture recover add-signing --retry`.
Omit `--retry` to observe the partial failure. The fixture does not
contact a signing service. Signing completion and recovery remain unverified.

### Plan & usage

Configure the [private product routes](../../linchpin/contracts/firm-apps/workflows/plan-usage-operator.md) before connecting Admin. Point `LINCHPIN_ADMIN_PLAN_CONFIG` at a JSON file containing `auth_origin`, `auth_installation_id`, `sign_origin` and `share_origin`. All three origins use trusted HTTPS. The file contains no credentials or receipt. The installation ID is the issuer's `lpa_` ID.

Launch with `scripts/cargo-local.sh run -p linchpin-admin`. Open **Plan & usage**, use **Sign in to your firm** if needed, then **Check plan and usage**. Sign and Share each have a receipt action. After an interrupted activation, check the product's current status before attempting a replacement.

An annual LP2 receipt covers both products. Use **Enter annual receipt**, paste it, then **Activate annual plan**. Admin sends the same receipt to Sign and Share and shows **Paid through** as the last paid UTC day. If only one product accepts it, Admin names that product, keeps the receipt in memory, and focuses **Retry annual activation**. A retry is an exact replay and does not extend the term. Leaving the task clears the kept receipt.

The same commands are available without a window through `linchpin-admin plan-usage --sign-in`, `linchpin-admin plan-usage`, and `linchpin-admin plan-usage --activate sign < receipt.txt` (or `share`, or `annual` for both). App and CLI share the OS-protected Auth credential. That credential flow is qualified on Linux. The explicit `--fixture` path uses synthetic observations.

### Share sender management

Configure `LINCHPIN_ADMIN_SHARE_CONFIG` with a JSON file containing
`auth_origin`, `auth_installation_id`, `share_installation_id`, and
`share_management_origin`. The
Share management origin is the private HTTPS listener, not the public recipient
origin. Sign in to Admin and open **Secure sharing** to check senders, manage
existing devices and issue an enrolment code. The service enforces each
operation and checks the expected Share installation. Auth supplies the
administrator-only active staff picker. Live synthetic verification is
available through **Run synthetic Share check** when Share has a plan binding
and can reach its configured public recipient origin. The check uses a fixed
test file, confirms the recipient received the same bytes, and does not consume
the monthly creation allowance. It does not verify backup or restore. A result
is an observation for the displayed origin and time; changing the installation,
origin or deployed bundle requires another check. While the task is open,
Admin rechecks the authorized context and clears the result if it changes or
cannot be checked.

Headless commands use the same protected credential: `linchpin-admin
share-management list`, `devices SENDER_ID`, `add AUTH_USER_ID DISPLAY_NAME`,
`disable SENDER_ID`, `revoke DEVICE_ID`, `verify`, and `people` for the authorized Auth
directory. Issue a code with `issue-code
SENDER_ID --secret-fd N`; on Linux, N must be an inherited writable pipe above
2. The code goes only to that pipe. After a withheld or interrupted write,
check current Share state before making another request.

For the Share host, bind the installation once with `share-server admin --db
FILE management bind --share-installation LPS_ID --auth-installation LPA_ID`.
This command refuses a conflicting binding or linked history with no binding;
it does not repair restores or clones. Configure the Share private management
listener and its Auth service credential separately. Admin and Share must use
matching installation IDs. See the [administration contract](../../linchpin/contracts/firm-apps/workflows/share-admin-proposed.md).

A fully synthetic Share admin rehearsal is maintained and run from the full
source checkout with the hosted-service helpers: build the Auth, Share, Admin
and Share CLI binaries and provide their paths and the existing viewer assets.
`TMPDIR` must be a private directory.
