# Linchpin Auth

Home for authentication work shared by Linchpin Sign and Share in this repository.
The deployment baseline is a law firm operating the apps on its own server, with
control over its users, credentials and email delivery.

This folder records scope and decisions. The server is the `linchpin-auth-server`
package in [`services/auth/`](./). It is not a general OAuth
server.

## Responsibilities

- Establish the signed-in person and bind sessions to the firm's deployment.
- Support firm-admin onboarding, user membership, disablement and session
  revocation as those flows are implemented.
- Provide an explicit authentication contract for Sign and Share, with separately
  scoped access to each API.
- Keep user credentials, tokens, code-delivery keys and signing keys server-side
  where applicable.
- Keep authentication operational independently of product licensing. Firms must
  be able to configure their own email delivery.

Each product API retains authorization over its own requests, documents and
operations. Email verification alone does not grant firm membership or product
access. External signing recipients and Share-link recipients retain their own
product-specific access flows.

The [browser application](../../deploy/app/README.md) presents management tasks
using task-based navigation. Roles determine allowed actions; each responsible
service enforces authorization. Auth and Admin remain distinct responsibilities.

## Sign-in and network access

Staff use an emailed code or passkey and must be active members of the firm.

The first administrator can also sign in without mail. The operator runs
`auth-server bootstrap-link --config FILE` on the server. It prints a link that
works once, for 15 minutes, until any sign-in has completed. The link registers
a passkey and signs in the administrator that setup created. It needs
`staff_bind_address`, because only the staff listener serves the page. The
operator can also turn mail off with `"email_delivery": "disabled"`. Set
`"mail_file"` instead of `email_delivery` to read the same value from a private
file that the browser application also reads. The file holds the setting only:
`{ "smtp": { ... } }`, `{ "executable": "..." }` or `"disabled"`. The service
user or root owns it, and no other account can read it. Both services read the
file for each message, so a change needs no restart. If the file is missing or
unsafe, no mail goes out, and queued notices and invitations wait. See the
[ADR 0012 amendment](../../docs/adr/linchpin/0012-staff-sign-in-and-private-network.md#amendment-first-administrator-link-2026-12-23).

An administrator can change the server in `mail_file` on the staff listener, at
`/mail`. The change needs a passkey of that administrator, registered before
the present sign-in, and then a code that the new server delivers. Auth tells each active administrator through the earlier
server and records the change in the audit record. The password never goes into
the database, a log or a page. Only STARTTLS and TLS are possible there, and Auth
does not connect to its own computer or to link-local addresses. Auth needs write
access to the folder of `mail_file`. The page cannot turn mail off. The operator
controls an executable and `email_delivery`; the page shows them as read-only.

The sign-in limits count each client address. Behind Tailscale Serve, set
`"staff_proxy": "tailscale_serve"` so that they count each device. Do not set it
for another proxy. See the
[amendment](../../docs/adr/linchpin/0012-staff-sign-in-and-private-network.md#amendment-sign-in-limit-for-each-device-2026-12-24).

The staff PWA reuses Auth's browser session over the firm's private HTTPS
origin. Linchpin browser application exchanges it for request-scoped delegated credentials on
the server. There is no desktop sign-in: ADR 0028 removed it. External recipients use separate product-specific public routes.

The [ADR index](../../docs/adr/linchpin/INDEX.md) points to the sign-in,
private network, admission and deployment details. See [RP recovery](../../docs/auth-rp-recovery.md) for
passkey recovery. The guided stack uses the firm's own mail server: one setting, `mail_file`, for
Auth and the app ([ADR 0023 amendment](../../docs/adr/linchpin/0023-single-admin-console.md#amendment-one-mail-setting-for-each-firm-2026-12-26)).
Auth owns the staff limit independently of the licensing authority.

## Development

Start scoped feature work from `dev`. Coordinate root Cargo, CI and
contract changes with other agents. Update the Auth server and its scoped checks when behavior changes.

See the [combined development guide](../../linchpin/docs/apps-development.md),
[Sign journey](../../linchpin/plans/workspace/linchpin-sign-user-journey-design.md)
and [Share specification](../../linchpin/docs/secure-share-spec.md). Existing issue
numbers refer to the private LawyerLabs development repository.

Use synthetic fixtures. Keep real credentials, client records, runtime databases
and generated keys outside Git. No live delivery, deployment or production
authentication is established by creating this folder.

Both Free and paid deployments allow up to ten active firm staff, including
administrators, shared across Sign and Share. Auth checks that limit inside
the membership transaction when an administrator creates or re-enables staff.
Disabling someone frees a place. An installation that already has more than
ten active members keeps those members and their access; it cannot add or
re-enable another member until the count is below ten. Sign-in, existing
administration and the last-active-administrator safeguard remain independent
of the licence service.
