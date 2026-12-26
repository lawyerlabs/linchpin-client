# ADR 0013: Online Auth admission for staff product management

**Status:** Accepted by the operator on 2026-12-14. Option A, the exact
Share audience, policy and timing profile, and documented limits are
approved in the
[Share administration contract](../../../linchpin/contracts/firm-apps/workflows/share-admin-proposed.md#approved-values).
Auth admission, Share management and staff routes, and staff-web delegation have branch implementations. See the [staff operation contract](../../../linchpin/contracts/firm-apps/staff-operations.md) for policy v2.

**Issues:** #219 (internal).
Reused by the AI service work in #189. Builds on
[ADR 0012](0012-staff-sign-in-and-private-network.md), which left token
format, audiences and revocation timing open.

[ADR 0014](0014-staff-browser-access.md) adds browser delegation through staff-web. [ADR 0015 decision 4](0015-firm-container-stack.md#4-sign-goes-through-a-linchpin-operated-api-relay) places the Sign staff check in staff-web for firm mode. Share and management retain the product check path. See the [ADR index](INDEX.md).

## Context

The Auth pilot (#239) signs staff in on native devices. Its session lookup
returns user, display name and device only. The firm key is the literal
`firm` in every installation, and administrator checks happen only inside
Auth. The native access token is private to `auth-client`. Share and the AI
service need staff management with firm-scoped authority. Each has its own
store. Share sender devices have separate credentials.

## Decision

Products admit staff management operations through an online Auth check.
The native client gets a short-lived delegated credential from Auth for one
issuer-bound audience. The product forwards it with one operation and a
typed target to a private, versioned Auth check API. The product calls with
a service credential bound to its audience and installation. Auth owns
identity, membership and role truth and decides each operation. The product
owns its resources and checks target binding inside its write transaction.
Each check names a phase: `admission` before preparation, `effect` just
before the write transaction, and `disclosure` just before a result is
sent, including after a committed write and before any target-dependent
error. A target-dependent error with no data uses one fixed error-disclosure
target under the same policy and model. The product holds no lock across
any RPC, caches no allow and uses each `effect` or `disclosure` decision
within a fixed admission budget. Unavailable, late, malformed or unknown
answers fail closed: no write before commit, and no disclosure. A denied
`disclosure` after a commit withholds the result and leaves the outcome
unknown to the caller; it does not undo the write. Auth installations get a stable random ID; the local firm
key never identifies an issuer.

**Note (2026-12-26):** [ADR 0028](0028-browser-only-staff-app.md) removed the native client and
`POST /native/delegate`. The browser application now gets each delegated
credential for the staff browser session.

The contract defines the protocol, the Share operations and their limits.
The AI service reuses the same protocol with its own audience and operation
names and keeps its own resource policy.

## Considered options

- **A. Online Auth admission (chosen).** Revocation in Auth takes effect for
  new checks immediately and bounds stale use to the admission budget. No
  role copy exists outside Auth. Cost: Auth is a runtime dependency of every
  management operation, and an outage blocks management. Recipients and
  sender devices do not depend on Auth.
- **B. Offline verification of audience-bound short-lived credentials.**
  Auth signs a token that the product verifies with a public key. It works
  during an Auth outage. Revocation waits for token expiry unless products
  also poll a revocation list, which brings back the online dependency. It
  adds key distribution, rotation and clock-skew rules, and role changes lag
  by the token life. Rejected for management, where prompt revocation
  matters more than availability.
- **C. Product-local role or admission replica.** Each product keeps a copy
  of membership and roles, synchronized from Auth. Checks are local and fast.
  It creates a second role model per product, synchronization lag and
  divergence on restore. Revocation depends on delivery of the change.
  Rejected; it contradicts "role truth stays in Auth".

## Consequences

- Auth needs an installation ID, a delegation endpoint, service credentials
  and the check API. `auth-client` needs a delegation call. Products need a
  check client and a private management listener.
- Option A cannot revoke atomically across services or undo committed
  effects. It bounds when a write may pass its gate after revocation, not
  when an already-gated commit completes; a late commit's result needs a
  fresh `disclosure` allow. The contract states the bound and
  its exclusions.
- An Auth restore from an older backup can bring back revoked authority.
  Admission stays off until current membership, roles and revocations are
  established; Share management is unavailable meanwhile.
- Disabling a staff user in Auth does not stop existing Share sender devices.
  Offboarding disables the Share sender first and reports each component as
  pending until it acknowledges.
- Share's server-local `share-server admin` stays a separate OS-operator
  capability and the current offboarding route (merged in #240).
- Recipient access to shares already sent ends only at share expiry. This
  decision keeps current lifetimes and limits and adds no purge.
- If approval changes a value, update the contract checklist; this decision
  stays unless the option changes.
