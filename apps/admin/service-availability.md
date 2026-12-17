# Service availability and backup evidence

This is a proposed consumer contract for #171 and #178. It does not register a route or grant permissions.

| Owner | Existing operation | Admin integration |
| --- | --- | --- |
| Share | The staff sender HTTP router uses Share device credentials. Server-local `share-server admin` manages devices, limits and audit data. | Neither surface supplies an authenticated firm readiness read. Do not adapt sender credentials or open the server database from Admin. |
| Sign | The native client prepares requests locally. The signing adapter owns provider and request operations. | Provider credentials and request operations are outside the availability check. A service-owned readiness read is needed. |
| Auth | ADR 0012 was accepted upstream in #168. Staff sign-in landed in #239: browser email code and passkey sign-in, native device sign-in through `crates/auth-client`, and browser staff administration at `/admin`. The native identity self-check `GET /native/session` returns only the user, display name and device; it supplies no firm or installation binding, Share audience or operation permission. | The agreed [Auth admission contract](../../linchpin/contracts/firm-apps/workflows/share-admin-proposed.md) and [ADR 0013](../../docs/adr/linchpin-dev/0013-auth-service-admission.md) are approved designs. Wait until Auth and each product have implemented and adopted them. Approval alone enables no protected read. Private network membership and sign-in alone grant no permission. |
| Operations | No backup verification response is supplied to Admin. | Report backup readiness as unverified until an operations owner provides evidence of a successful backup and restore check. |

Each product should expose its own read when it can authenticate a staff principal
and authorize the availability action for the current firm. Keep it on internal
private routes. Do not route it through the recipient site. Return only the owning
service identity and its readiness result. Keep provider configuration, records,
tokens, storage paths and diagnostics out of the response.

Distinguish unreachable, sign-in required, sign-in refused, account disabled,
permission denied, unavailable capability, empty data and a service failure as
the owning component can substantiate them. A TCP or HTTP response does not prove
service readiness. A failed refresh, logout, revoked permission, or switched firm
must discard current evidence. Bind async results to their request and context.
Require no real credentials or delivery for verification.

Until those contracts exist, the default client makes no network request. The
explicit synthetic modes exercise empty, denied and failed-then-recovered responses.
Their results cannot complete firm setup or verify backups.

The fixture cases are original synthetic scenarios authored for this workspace.
They contain no copied records, email addresses, hostnames, or credentials.

The [private identity pilot](https://github.com/lawyerlabs/linchpin-dev/issues/180)
tracks Sign's desktop identity proof. Its initial
[contract qualification](https://github.com/lawyerlabs/linchpin-dev/issues/181)
is an upstream dependency for Admin. Admin still needs a service audience and
availability permission agreed for each product before wiring protected reads.
