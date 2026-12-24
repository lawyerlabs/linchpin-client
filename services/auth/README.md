# Linchpin Auth

Home for authentication work shared by Linchpin Sign and Share in this repository.
The deployment baseline is a law firm operating the apps on its own server, with
control over its users, credentials and email delivery.

This folder records scope and decisions. The server is the `linchpin-auth-server`
package in [`services/auth/`](./). It is not a general OAuth
server.

## Responsibilities

- Establish the signed-in person and bind sessions/devices to the firm's deployment.
- Support firm-admin onboarding, user membership, disablement and session/device
  revocation as those flows are implemented.
- Provide an explicit authentication contract for Sign and Share, with separately
  scoped access to each API.
- Keep user credentials, tokens, code-delivery keys and signing keys server-side
  where applicable; desktop session secrets belong in OS-protected storage.
- Keep authentication operational independently of product licensing. Firms must
  be able to configure their own email delivery.

Each product API retains authorization over its own requests, documents and
operations. Email verification alone does not grant firm membership or product
access. External signing recipients and Share-link recipients retain their own
product-specific access flows.

The [firm administration console](../../apps/admin/README.md) presents management tasks
using task-based navigation. Roles determine allowed actions; each responsible
service enforces authorization. Auth and Admin remain distinct responsibilities.

## Sign-in and network access

Staff use an emailed code or passkey and must be active members of the firm.

The first administrator can also sign in without mail. The operator runs
`auth-server bootstrap-link --config FILE` on the server. It prints a link that
works once, for 15 minutes, until any sign-in has completed. The link registers
a passkey and signs in the administrator that setup created. It needs
`staff_bind_address`, because only the staff listener serves the page. The
operator can also turn mail off with `"email_delivery": "disabled"`. See the
[ADR 0012 amendment](../../docs/adr/linchpin/0012-staff-sign-in-and-private-network.md#amendment-first-administrator-link-2026-12-23).

The sign-in limits count each client address. Behind Tailscale Serve, set
`"staff_proxy": "tailscale_serve"` so that they count each device. Do not set it
for another proxy. See the
[proposed amendment](../../docs/adr/linchpin/0012-staff-sign-in-and-private-network.md#amendment-sign-in-limit-for-each-device-2026-12-24).

The staff PWA reuses Auth's browser session over the firm's private HTTPS
origin. Linchpin browser application exchanges it for request-scoped delegated credentials on
the server. Existing desktop clients use the separate browser-to-loopback
device flow. External recipients use separate product-specific public routes.

The [ADR index](../../docs/adr/linchpin/INDEX.md) points to the sign-in,
private network, admission and deployment details. See [native Auth](../../docs/auth-native.md)
for the device flow and [RP recovery](../../docs/auth-rp-recovery.md) for
passkey recovery. The firm-stack target uses the mail relay in ADR 0015.
Auth retains its configured sendmail interface and owns the staff limit
independently of the licensing authority.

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

The native administrator directory at `GET /native/admin/users` returns
bounded pages of active firm members (ID, display name and email). A live
native device session and the current firm-administrator role are checked in
the same transaction as each read. The response is private and `no-store`;
it grants no permission in a product service. Admin uses it to select an
existing person for Share sender management.

Both Free and paid deployments allow up to ten active firm staff, including
administrators, shared across Sign and Share. Auth checks that limit inside
the membership transaction when an administrator creates or re-enables staff.
Disabling someone frees a place. An installation that already has more than
ten active members keeps those members and their access; it cannot add or
re-enable another member until the count is below ten. Sign-in, existing
administration and the last-active-administrator safeguard remain independent
of the licence service.
