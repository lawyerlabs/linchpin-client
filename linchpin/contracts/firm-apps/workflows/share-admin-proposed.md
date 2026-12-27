# Share administration contract

> **Changed by ADR 0028.** Auth no longer has a native sign-in, `POST /native/delegate`,
> `GET /native/session` or `GET /native/admin/users`. The browser application gets each
> delegated token through `POST /internal/v1/session/delegate`. In admission replies,
> `device_id` is the browser session and `device_revoked` means that it was signed out.
> Share's own sender devices do not change.

For #219. **Status: agreed by the operator on 2026-12-14.** **Note (2026-12-26):** Most routes now
exist (`ee/services/share/src/sender_management.rs`), and `enrol --secret-fd` is built.
"Pending" and "not implemented" passages below are history. Not qualified. The
operator chose online Auth admission (Option A in
[ADR 0013](../../../../docs/adr/linchpin/0013-auth-service-admission.md)).
The exact strings, numbers and limits in [approved values](#approved-values)
were approved by the operator on 2026-12-14. The accepted
[staff identity ADR](../../../../docs/adr/linchpin/0012-staff-sign-in-and-private-network.md)
governs the boundary.

This contract covers staff management of Share: readiness, senders,
enrolment codes, devices and synthetic verification. Policy writes and
audit export are deferred. The admission protocol is product-neutral. The
AI service (#189) reuses it with its own audience and operations. Each
product keeps its own resource policy.

## Glossary

- **Auth installation:** One running Auth deployment and its database.
  `auth_installation_id` names it. It is the issuer of every staff credential
  and every admission decision.
- **Share installation:** One Share deployment and its database.
  `share_installation_id` names it. It is unrelated to the Auth ID.
- **Local firm key:** The firm row key inside one Auth database. Today it is
  always the literal `firm`. It is not unique across installations and never
  identifies a firm alone.
- **Staff principal:** The triple Auth user, Auth native device and Auth
  installation. All three come from Auth. A caller never supplies them.
- **Firm administrator:** An active Auth user with Auth's administrator flag.
  Auth owns this role.
- **Delegated credential:** A short-lived opaque bearer that Auth issues to
  a signed-in native device for exactly one audience.
- **Audience:** The fixed name of one product management surface, for
  example `linchpin:share:management`. Auth binds it to a delegated
  credential at issue and to a service credential at provisioning.
- **Service credential:** The secret that one product installation uses to
  call the Auth check API. It is bound to one audience and one product
  installation. It grants no staff authority.
- **Admission check:** One online Auth decision for one staff principal,
  audience, operation, phase and typed target.
- **Check phase:** Why a check is made. `admission` lets a request start
  preparation. `effect` lets it write. `disclosure` lets it send a result.
  All three use the same API and policy.
- **Error disclosure:** A `disclosure` check whose target is
  `{"type": "operation_error", "id": "<product_installation_id>"}`. It lets
  the product send only a fixed, non-identifying error code.
- **Admission budget:** The longest time from sending an `effect` or
  `disclosure` check to the product's gate before the write or the first
  response byte.
- **Share sender:** A Share-owned record that can enrol Share devices.
  Under this contract it links to one Auth user by stable IDs.
- **Share device:** A Share-owned device with Share's own device
  credentials. It is independent of the Auth native device.
- **OS operator:** A person with shell access to the Share host and its
  database file. This is the current `share-server admin` authority.

## Current implemented pilot

Facts at base `1731503cf`. Cited lines are at that commit. Auth, Share and
`auth-client` source there is unchanged from `d2b6472e0`.

- `/native/session` returns exactly `user_id`, `display_name` and
  `device_id` (`services/auth/src/router.rs:977-989`; client type
  `crates/auth-client/src/transport.rs:62-68`). It has no firm, installation,
  audience or permission. `DevicePrincipal` states "No product permission
  implied" (`services/auth/src/store/native.rs:52-58`).
- The native access token stays private to `auth-client`. The field is
  private (`crates/auth-client/src/client.rs:26-33`) and only the crate's
  transport sends it, to Auth (`crates/auth-client/src/transport.rs:152-161`).
  It is not a Share bearer. Access lasts 600 seconds and refresh rolls for 30
  days (`services/auth/src/store/native.rs:27-31`).
- The firm key is the literal `firm`. The schema admits only that row
  (`services/auth/src/store/schema.sql:4-7`), and bootstrap and native writes
  insert it (`services/auth/src/store/mod.rs:124`,
  `services/auth/src/store/native.rs:125`, `services/auth/src/store/native.rs:195`).
  No installation ID exists.
- Administrator checks are Auth-internal. They read `users.is_admin` with
  a browser session (`services/auth/src/store/challenge.rs:510-533`,
  `services/auth/src/store/membership.rs:174-180`,
  `services/auth/src/router.rs:378-380`). The flag is set only at user
  creation (`services/auth/src/store/membership.rs:37-60`). No operation
  changes or removes it.
- Disabling a user sets `active = 0` and, in the same transaction, revokes
  that user's sessions, login transactions, passkey ceremonies, recovery
  grants, pending native codes and native devices
  (`services/auth/src/store/membership.rs:88-118`). It keeps `is_admin`.
  Re-enabling sets `active = 1` only (`membership.rs:85-87`). It restores no
  revoked credential, but a new sign-in makes the kept administrator flag
  effective again.
- Share has a separate store. Senders hold a display name and email with no
  Auth link (`ee/services/share/src/store/schema.sql:2-8`). Sender-device
  requests check token, device and sender state in one query
  (`ee/services/share/src/store/credentials.rs:43-59`). Share has no
  installation or firm ID.
- Enrolment codes are 128-bit, last 900 seconds and are stored as hashes
  (`ee/services/share/src/store/admin.rs:124-125`,
  `ee/services/share/src/store/admin.rs:169-186`). Redemption is single-use and
  refuses a disabled sender (`ee/services/share/src/store/credentials.rs:142-160`).
  Issuing a code does not invalidate earlier unredeemed codes for the same
  sender. Each redemption makes a new device.
- The only management surface is server-local `share-server admin`. It opens
  the database directly (`ee/services/share/src/cli.rs:1-25`,
  `docs/operations/share.md:69-85`). `enrol` prints the plaintext code and
  its expiry to standard output (`ee/services/share/src/cli.rs:214-218`). No
  Share route accepts staff credentials
  (`ee/services/share/src/http.rs:95-120`).
- Recipient routes do not check sender or device state. Shares a disabled
  sender already committed stay open to recipients until they expire, at most
  `max_expiry_secs` (default 2,592,000 seconds,
  `ee/services/share/src/config.rs:30`). No purge command exists
  (`docs/operations/share.md:109`).

PR #240 (merged) added the server-local CLI offboarding procedure
(`docs/operations/share.md:102-109`). That procedure stays the current v1
route. This contract does not replace it or claim that the future
management API completes it. This contract keeps recipient lifetimes and
existing limits unchanged and adds no purge requirement.

## Identity and binding

### Installation IDs

- Auth mints `auth_installation_id` once from the OS random source and
  stores it in its database. Format: `lpa_` and 32 lowercase hex characters.
  An existing pilot database gets one from an explicit server-local Auth
  command. Nothing derives it from the origin, RP ID, hostname or firm key.
- Share mints `share_installation_id` the same way, with prefix `lps_`.
- A Share sender link and every admission are scoped by
  `auth_installation_id`. The local firm key is recorded with it but never
  used alone.

### Provisioning and origin binding

The operator binds Share to one Auth installation through server-local Share
configuration:

- `auth_installation_id`;
- the canonical private HTTPS Auth origin, validated against the configured
  trust, with redirects and proxy environment variables disabled;
- the path of a service credential file.

An Auth server-local command mints the service credential. It binds the
credential to one audience and one `share_installation_id`, stores only its
hash and shows the value once. At most two credentials per binding are live,
for rotation. The audience is a constant in Share code, not a setting.

An Auth origin change keeps the installation ID. The operator updates the
Share setting. Every admission response must echo the configured
`auth_installation_id`; a mismatch fails closed. A caller-supplied ID,
header, email, network address or private-network membership is never
authority.

### Backup, restore, clone and migration

- **Restore of the same installation** keeps its ID. An older Auth backup
  can bring back active members, administrator flags, browser sessions,
  native devices, pending native codes and recovery grants that were later
  revoked. Keep the check API off until the operator establishes that
  membership, roles and revocations are current, for example by re-applying
  every later disable from records. Revoking native devices alone is not
  enough. If current authority cannot be established, the check API stays
  off and Share management stays unavailable. No automated reconciliation
  exists or is proposed here.
- **Clone:** Never run two live copies with one ID. A test clone keeps the
  check API off or gets a new ID and no product binding.
- **Migration** to a new host stops the old copy first and keeps the ID.
- **A new Auth ID** is a new issuer. Share links to the old ID become
  unknown. They are not mapped by email or display name. A future explicit
  relink operation is required.
- Share restore follows the [Share runbook](../../../../docs/operations/share.md).
  A fresh-origin recovery gets a new `share_installation_id` and a new
  service credential.

### Sender link

A Share sender links to `(auth_installation_id, auth_user_id)`. Share owns
the sender, its devices, its enrolment codes and its device credentials. At
most one sender per Share installation links to one Auth user. Email is
never the link. The future management add does not take email as identity;
what Share retains of the current email column is a follow-up decision.

Senders without a link (all current senders) stay valid for their existing
Share devices. Management may list and disable them, because disable only
removes access. Management refuses to issue enrolment codes for them with
`sender_unlinked`. Nothing links a legacy sender implicitly.

### Scope

Only staff management routes use this contract. Public recipient routes and
current Share sender-device routes (enrol, refresh, shares) stay unchanged.
They never require an Auth credential. Management routes live on the
private Share listener only, as in [installation and evidence](#installation-and-evidence).

## Credential presentation

1. The native app asks `auth-client` for a delegated credential for one
   audience. `auth-client` sends `POST /native/delegate` to Auth with its
   native access token as `Authorization: Bearer` and JSON
   `{"audience": "<audience>"}`.
2. Auth checks the native access token as `/native/session` does. It
   checks that the audience is registered. It then issues a 256-bit random
   token, stores only its hash with user, device, installation, audience and
   expiry, and returns `delegated_token`, `audience`,
   `auth_installation_id` and `expires_at`.
3. Expiry is 300 seconds after issue, capped by the device family expiry.
   The client does not refresh it; it asks for a new one. Revoking the device
   or disabling the user makes it invalid at the next check.
4. The app sends the delegated token to Share as `Authorization: Bearer`.
   It holds the token in memory only.
5. Share never stores, logs or forwards the token, except in the check
   request body to its configured Auth origin.

The native access token and the refresh credential are never sent to
Share. No shared, static or long-lived production staff token exists. A
delegated token for one audience is denied for every other audience.

## Auth check API

Auth serves `POST /internal/v1/admission/check` on its private HTTPS origin.

**Caller binding.** Share sends its service credential as
`Authorization: Bearer`. Auth finds the credential's bound audience and
`product_installation_id`. A request whose `audience` or
`product_installation_id` differs from that binding gets HTTP 403 and no
decision. The issuer-bound audience is the one stored with the delegated
token. The request field only confirms it.

**Request.** `Content-Type: application/json`, at most 4096 bytes:

```json
{
  "version": 1,
  "request_id": "<32 lowercase hex, fresh per check>",
  "audience": "linchpin:share:management",
  "product_installation_id": "lps_<32 hex>",
  "operation": "share.enrolment_code.issue",
  "phase": "effect",
  "target": { "type": "share_sender", "id": "snd_...", "auth_user_id": "<linked user>" },
  "subject_token": "<delegated token>"
}
```

**Decision.** Auth evaluates in one read transaction:

1. Find the delegated token by hash. Unknown or malformed: deny
   `not_authenticated`.
2. Token audience equals the bound audience. Else deny `wrong_audience`.
3. User active: else deny `account_disabled`. Auth checks this before the
   device, because disabling a user revokes that user's devices in the same
   transaction, and the contract's scenarios expect `account_disabled`.
4. Device not revoked and token and family not expired: else deny
   `device_revoked` or `expired`.
5. Operation is in the audience registry: else deny `unknown_operation`.
6. `phase` is `admission`, `effect` or `disclosure`, the operation has that
   phase, and the target type is the one the registry lists for the
   operation: else deny `invalid_target`. The one exception is the error
   disclosure target `operation_error`. Auth accepts it for every registered
   operation, only in the `disclosure` phase, only with `id` equal to the
   caller's bound `product_installation_id` and no other target field. Any
   other use is denied `invalid_target`.
7. The registry marks `share.sender.add` and `share.enrolment_code.issue` as
   having a target user. For these, in the `effect` and `disclosure` phases,
   `target.auth_user_id` is required; a missing value is denied
   `invalid_target` and never treated as a principal-only check. Auth looks
   the user up in its own database. It must exist, be active and belong to
   this installation's firm row. Else deny `target_user_inactive`. Auth
   skips this step in the `admission` phase or for the
   `operation_error` disclosure target. A request that carries `auth_user_id` with
   either of them is denied `invalid_target`.
8. The principal meets the operation's Auth policy: else deny
   `not_permitted`.

The registry lists phases per operation: reads have `admission` and
`disclosure`; mutations and synthetic verification have all three. Step 8
applies to the `operation_error` target unchanged, so an error disclosure
needs the same role as the operation itself. Every
phase uses the same policy, so a later phase never needs more authority than
`admission`; it re-proves it at a later time with the canonical target.

For the `auth_user` target type, `id` equals the Auth user ID; in the
`effect` and `disclosure` phases `auth_user_id` carries it too, and Auth
denies `invalid_target` if the two differ. Auth denies `invalid_target` for
`auth_user_id` on any operation that has no target user.

Auth does not interpret product target IDs. Share checks them. Auth uses
one admission model for every audience; only the operation registry and
policy differ per product. The AI service uses the same phases.

**Response.** HTTP 200 with `Cache-Control: no-store`, at most 4096 bytes,
unknown fields rejected:

```json
{
  "version": 1,
  "request_id": "<echo>",
  "decision": "allow",
  "deny_reason": null,
  "auth_installation_id": "lpa_<32 hex>",
  "firm_id": "firm",
  "user_id": "...",
  "device_id": "...",
  "audience": "<echo>",
  "product_installation_id": "<echo>",
  "operation": "<echo>",
  "phase": "<echo>",
  "target": { "...": "<echo>" },
  "policy_version": 1,
  "decided_at": 1797000000000
}
```

An allow has `deny_reason: null` and every identity field present and
non-empty. A deny has a non-null `deny_reason` and `user_id`, `device_id`
and `firm_id` set to null in every case, so a deny never discloses
identity. `auth_installation_id`, the echoes, `policy_version` and
`decided_at` are present on both. `decided_at` is Unix milliseconds for
audit only.

**Share validation.** Share accepts an allow only if every echo equals its
request, including the phase and the target type, `version` is 1, `auth_installation_id` equals configuration,
`firm_id` equals the key recorded at binding and the identity fields are
complete. Share accepts a deny only if it follows the deny shape above. Share uses its own monotonic
clock for freshness, so clock skew between hosts does not matter.

**Failure.** Connect, TLS, a timeout over 2000 ms, non-200 status, a
redirect, an oversized or malformed body, an unknown field, version,
decision or reason, or any echo mismatch is `admission_unavailable`. After
a failed `admission` or `effect` check Share makes no business write. After
any failed check Share discloses nothing. Share does not retry a check
inside one request.

Share keeps no copy of Auth roles or policy. Each check carries one
operation; Auth answers it.

**Use of an error-disclosure allow.** Share may use it only to send one of
the fixed codes `not_available` or `sender_unlinked`, with no body field
other than the code. It never authorizes an enrolment code, a record ID, a
list, readiness data, a display name, a timestamp or a business write.

## Operation matrix

Proposed first-release policy (`policy_version` 1): each operation requires
an active firm administrator. Auth evaluates it from its own role data.
Share adds no product-local roles.

The following matrix records the approved design. Implemented routes are
served only on the private Share management listener, with JSON bodies, the delegated
credential as `Authorization: Bearer`, and `Cache-Control: no-store` on
every response.

The target column is the canonical target for the `effect` and
`disclosure` phases. The `admission` target carries only the type and the
ID from the route, without `auth_user_id`.

| Share operation and proposed route | Auth operation, canonical target | Share binding checks after allow | Denied or failed outcome |
| --- | --- | --- | --- |
| Read readiness: `GET /manage/v1/readiness` | `share.readiness.read`, `share_installation` | Target is this installation | 401, 403 or 503; no readiness data |
| List senders: `GET /manage/v1/senders?after=SENDER_ID` | `share.sender.list`, `share_installation` | Page only this installation's senders. Show ID, display name, link state, the linked `auth_user_id` and `disabled_at`, not email. | Same; no rows |
| Add sender: `POST /manage/v1/senders` with `{"auth_user_id", "display_name"}` | `share.sender.add`, `auth_user` with `auth_user_id`. Auth requires the target user to exist, be active and belong to this installation's firm. | Inside the write transaction: no sender already links to that Auth user | Same; no row. Already linked: no row, then a canonical `disclosure` check with the same `auth_user` target before 409 `already_linked` with that sender's ID. A disabled linked sender: 409 `already_linked` with its ID and `"disabled": true`; the client enables it |
| Disable sender: `POST /manage/v1/senders/{sender_id}/disable` | `share.sender.disable`, `share_sender` | Sender exists in this installation; idempotent | Same; no change. Unknown: 404 `not_available` |
| Enable sender: `POST /manage/v1/senders/{sender_id}/enable` | `share.sender.enable`, `share_sender` | Sender exists in this installation; idempotent. Enabling a disabled sender revokes its earlier devices and retires pending enrolment codes; the member enrols again. | Same; no change. Unknown: 404 `not_available` |
| Issue or reissue enrolment code: `POST /manage/v1/senders/{sender_id}/enrolment-code` | `share.enrolment_code.issue`, `share_sender` with the stored linked `auth_user_id`, required. Auth requires that user to be active. | Sender exists, is not disabled and still links to the checked user | Same; no code. Unlinked: 409 `sender_unlinked` |
| List devices: `GET /manage/v1/devices?sender=SENDER_ID` | `share.device.list`, `share_installation` or `share_sender` | Sender, if given, is in this installation | Same; no rows |
| Revoke device: `POST /manage/v1/devices/{device_id}/revoke` | `share.device.revoke`, `share_device` | Device exists in this installation; idempotent | Same; no change. Unknown: 404 `not_available` |
| Synthetic verification: `POST /manage/v2/installations/{share_installation_id}/verification/synthetic` | `share.verification.synthetic`, `share_installation` | A fixed, service-generated test share only | Same; no result; a committed operation whose disclosure fails returns `result_withheld` |
| Verification context: `GET /manage/v2/installations/{share_installation_id}/verification/context` | `share.verification.synthetic`, `share_installation` | Target is this installation | Same; no context |

Share stores an `auth_user_id` only after an allow in which Auth confirmed
it. Share never treats the caller's value as proof that the user exists.

For enrolment issue, Share reads the sender's stored link during
preparation, after the `admission` allow. An unknown or foreign sender
gets no `effect` check and ends with `not_available`; an unlinked sender
ends with `sender_unlinked`. Both outcomes go out only after an error
disclosure. A linked sender gets `effect` and `disclosure` checks with the
stored `auth_user_id`. Missing link data never downgrades an `effect` or a
data `disclosure` check.

Share returns every deny before any target-dependent result, so a deny
reveals nothing about targets. After the allows, an unknown target, another
installation's target and a mismatched link all return the same
`not_available`.

HTTP mapping: `not_authenticated` and `expired` give 401
`staff_auth_required`. `account_disabled`, `device_revoked`,
`wrong_audience`, `not_permitted`, `invalid_target` and
`target_user_inactive` give 403 with that reason. `unknown_operation`,
`admission_unavailable` and `admission_expired` give 503. After a committed
write, a failed `disclosure` check returns `result_withheld` with the
underlying reason and its status.

**Headless.** A headless client is any program that uses these routes
directly. It gets its delegated credential through the same `auth-client`
native sign-in and `POST /native/delegate`, and Share makes the same checks
as for Admin. No password, API-key or public Auth route exists for headless
use. Auth identifies Share only by its service credential, never by
headers, source address or network membership.

Server-local `share-server admin` is a distinct OS operator capability. It
is not a staff principal and makes no Auth check. Do not expose it through a
remote route, Admin or a wrapper.

## Commit and disclosure boundary

Each check names its phase. Share holds no runtime, storage or admission
lock across any Auth RPC. The AI service applies the same rule to Auth and
provider IO. Each check has its own fresh `request_id`, and Share matches
the echoed phase, operation and target to that check.

**Read** (readiness, lists): at least two checks.

1. Validate the request shape.
2. `admission` check. A deny or failure ends the request with no target
   lookup.
3. Collect the data in one read transaction. Disclose nothing. Release it.
4. `disclosure` check, recording its monotonic send time `s_d`.
5. Check that the binding and request context still equal the captured
   ones, and that at most 2000 ms passed since `s_d`. Then start the
   response.

**Mutation** (add, disable, issue, revoke): at least three checks.

1. Validate the request shape.
2. `admission` check, as above.
3. Prepare: read the target state in a short read transaction, for example
   the sender's stored link. Disclose nothing. Release it.
4. `effect` check with the canonical target, recording `s_e`.
5. Open the Share write transaction. First check that at most 2000 ms passed
   since `s_e`. Then recheck that the target state and binding equal the
   prepared state, including that a sender's stored `auth_user_id` equals
   the one in the `effect` check. Write, then commit.
6. `disclosure` check with the same canonical target, recording `s_d`.
7. Gate as in read step 5, then send the result.

**Early outcomes.** A target-dependent outcome without a commit also needs
a fresh `disclosure` check and gate before Share replies. This covers a
preparation that finds an unknown, foreign or unlinked target, a read with
an unknown sender filter, and a write transaction that finds a mismatch or
an existing link and rolls back. Share releases the transaction first.

- `already_linked` carries a sender ID, so it needs a canonical
  `disclosure` check with the request's `auth_user` target. Auth requires
  that user to be active, as for the add itself.
- `not_available` and `sender_unlinked` use an error disclosure.
- Either way, Share then applies the read step 5 gate, comparing the
  subject and request context with those captured at `admission`. A deny,
  failure or expired gate returns the deny status, or 503
  `admission_expired`, and nothing about the target.

Outcomes that do not depend on the target need no further check: a request
shape error, an Auth deny, and an `admission_expired` gate before the
target is read.

**Synthetic verification:** `admission`, then `effect` before the run makes
its first synthetic write, then the run, then `disclosure` before the
result. The run's later synthetic writes belong to the effect admitted at
its gate.

**Outcomes.**

- A deny, failure or expired gate before the write transaction commits:
  Share writes nothing, discloses nothing and returns the deny status, or
  503 `admission_expired` for an expired gate.
- After the commit, a deny, failure or expired gate on the `disclosure`
  check: Share withholds the result and returns `result_withheld` with the
  reason, status 401, 403 or 503 as mapped above. The write stays
  committed. Share does not report it as rejected or rolled back. For the
  caller the outcome is unknown. Admin and headless clients do not retry
  automatically, and never retry an enrolment code issue.

A check response that arrives after its budget is discarded, even an allow.
No allow is cached or reused. Every retry, including a retry of an
idempotent operation, is a new request with all its own checks. Idempotence
means a repeated allowed request has the same effect. It does not let a
retry succeed after the permission is lost.

**Race bound.** Let `T` be the Auth commit that disables the account,
revokes the native device or, in future, removes the administrator role.

- A check that Auth decides after `T` denies, in every phase, even if an
  earlier check allowed.
- A check that Auth decided before `T` was sent before `T`. Its gate passes
  only within 2000 ms of its send, so before `T + 2000 ms`.
- So no Share management write passes its gate, and no response byte that
  carries a result starts, later than 2000 ms after `T`. Measure from the
  Auth revocation commit to the Share gate on Share's monotonic clock.
- Not bounded: completion of a write that passed its gate (commit, fsync,
  SQLite busy wait); a synthetic run's writes after its `effect` gate;
  network delivery of a response that started in time; the Admin display;
  and effects committed before `T`. These may complete after
  `T + 2000 ms`. A write that completes late discloses its result only
  through a fresh `disclosure` allow.

Committed effects stay. Revocation does not roll back a sender add, a
device revoke, a pending code or a disclosed enrolment code. Another
administrator reviews the Share audit and uses normal operations to reverse
an effect: disable the sender, revoke the device, or reissue the code to
invalidate it.

## Revocation and offboarding

| Revocation (authoritative commit) | Management admission and disclosure | Share sender devices | Honest race |
| --- | --- | --- | --- |
| Auth account disabled (Auth commit) | Every check decided after the commit denies. No write passes its gate and no response byte starts later than 2000 ms after it. | **Not revoked.** Existing Share device credentials keep working. | A write whose `effect` check was decided before the commit may pass its gate within 2000 ms and complete later, with no completion bound. Its result is then withheld unless a `disclosure` check allows. |
| Auth native device revoked (Auth commit) | Same, for that device. Other devices of the user are unaffected. | Not affected | Same |
| Auth administrator role removed (future Auth commit) | Same, with `not_permitted`. Today no operation removes the role; disabling the user keeps the flag but removes active authority. | Not affected | Same |
| Share sender disabled (Share commit) | Management can still list and disable. Enrolment issue is refused. | Device requests whose transaction starts after the commit are refused. Unredeemed codes cannot be redeemed. | Requests committed before it stand. Shares already sent stay open to recipients until they expire. |

**Offboarding order.** Disable Share first, then Auth:

1. Disable the Share sender, through management or the current server-local
   CLI route. The durable acknowledgement is a successful disable response
   after commit, confirmed by a sender listing that shows `disabled_at`.
2. Disable the Auth user.

If Share is unavailable, the operator may still disable Auth at once. That
never widens access. Offboarding stays "Share pending" until the Share
acknowledgement exists. If Auth is unavailable after the Share
acknowledgement, it stays "Auth pending". Admin reports completion only when
both acknowledgements exist. No fixed cross-service completion time is
claimed.

**Documented limits.** Option A cannot give atomic cross-service
revocation, rollback of durable effects or recall of disclosed data. Auth
disable alone does not stop Share sender devices; Share would have to check
Auth on every sender request for that, which this contract does not propose.
Recipient access to shares already sent ends only at share expiry; this
contract keeps current lifetimes and limits and adds no purge. A withheld
result does not mean the effect did not happen. The bounds above are the
full guarantee.

## Enrolment codes

Proposed Share store change. A code row is **pending** while its `used_at`
and a new `invalidated_at` column are both null. Expiry does not change the
state; an expired pending code simply fails to redeem.

- **Invariant:** at most one pending row exists per sender.
- Issue and reissue are one operation. In one Share write transaction it
  sets `invalidated_at` on every pending row of the sender, including
  expired ones, then inserts the new row. SQLite's write transaction
  serializes concurrent issues from the service and the CLI. A partial
  unique index on `sender_id` where `used_at IS NULL AND invalidated_at IS
  NULL` enforces the invariant. Its predicate does not depend on the clock.
- Redemption also requires `invalidated_at IS NULL`.
- Invalidation is terminal. A consumed, expired, invalidated or unknown code
  never becomes usable again.
- Reissue does not revoke a device. If the lost code was already redeemed,
  that device stays. The administrator lists the sender's devices and
  revokes any that the sender does not recognize.
- Lost or withheld response: neither Admin nor a headless client retries
  automatically. The user chooses reissue, which makes fresh checks and
  invalidates the lost code if it is still pending.
- Before releasing a code, after the `disclosure` allow, Share confirms in a
  short read transaction that the sender is still enabled and the code row
  is still pending. Otherwise it withholds the code with `result_withheld`.
- The plaintext code appears only in the authorized response body, with
  expiry and `Cache-Control: no-store`. It never enters logs, audit,
  history, evidence, persistence, browser caches, automatic clipboard writes
  or general output. Share keeps only the hash, expiry and state. The audit
  records the issue event without the code.

**Note (2026-12-26):** The follow-up requirements below are now built. `enrol` requires
`--secret-fd`.

**CLI, at 2026-12-14.** The v1 `enrol` command prints the plaintext code to
standard output (`ee/services/share/src/cli.rs:214-218`). It stays the current
v1 route. It is **unqualified** under this contract's secret-output rule.

**CLI, follow-up requirements (not implemented).**

- Because the invariant lives in the Share store, `enrol` also invalidates
  earlier pending codes.
- `enrol` takes `--secret-fd N`. It writes the code, one line, only to that
  inherited descriptor, then closes it. Standard output and standard error
  carry only the sender ID, expiry and a fixed confirmation.
- It refuses before creating a code when `--secret-fd` is absent, when `N`
  is 0, 1 or 2, when the descriptor is not open for writing, or when
  `fstat` does not report a pipe or socket. Regular files, terminals and
  other types are refused. No argument, environment variable or file path
  carries the code.
- If the write to the descriptor fails after the code row commits, the
  command reports `result_withheld` and does not retry. The operator
  reissues.
- The runbook's Compose route (`docker compose exec -T`) forwards only
  standard streams. The follow-up must document and qualify a route that
  passes the operator's pipe to the process. Until then CLI enrolment
  through Compose stays unqualified.

**Other retries.** After fresh checks allow, disable sender and revoke
device are idempotent and return the same success. A request that ended in
`result_withheld` has an unknown outcome for the caller; a retry is a new
request with fresh checks, and the caller reads current state after it. Add sender is unique per
Auth user; a repeat returns `already_linked` and the existing sender ID
within this installation. Readiness and lists are reads. None of these
responses differ between an unknown target and another installation's
target.

## Admin context epochs

Admin binds each pending request to an epoch: Share installation, Auth
installation, firm key, audience, user, device and sign-in session. Admin
discards pending requests and shown results on sign-out, failed refresh, a
revoked or denied permission, an origin, firm or issuer change, and a newer
request for the same view. Discarding a result does not undo a committed
write. After a discard, Admin reads current state again.

## Specified scenarios

These are test specifications. None has been executed. Use synthetic data.

1. Two Auth installations A and B, both with firm key `firm`. Share is bound
   to A. A delegated token from B is unknown to A: 401
   `staff_auth_required`, the same as any unknown token, so nothing reveals
   that B exists. Zero writes, no disclosure.
2. Share's configured Auth origin answers with `auth_installation_id` B:
   503 `admission_unavailable`. Zero writes, no disclosure.
3. A token delegated for the AI audience sent to Share: 403
   `wrong_audience`. A Share token sent to the AI service: the same.
4. A Share service credential sending the AI audience: Auth returns HTTP
   403 with no decision; Share returns 503.
5. Target from another Share installation: `not_available`, the same as
   unknown.
6. Add sender for an Auth user that is disabled or unknown in A: the
   `effect` check denies `target_user_inactive`, no row.
7. Enrolment `effect` check without `auth_user_id`: denied
   `invalid_target`, never evaluated as principal-only. An `admission`
   check with `auth_user_id`: denied `invalid_target`. A response that
   echoes another phase, operation, target or `request_id`: 503, zero
   writes.
8. Sender link changed between preparation and the write transaction: the
   transaction rolls back, then after an error disclosure returns
   `not_available`, zero writes.
9. Account disabled before the `admission` check: 403 `account_disabled`,
   zero writes. Disabled after `admission` but before `effect`: the `effect`
   check denies, zero writes. Disabled after the `effect` allow: if the gate
   is within 2000 ms of the `effect` send, the write may commit and the
   audit shows it; otherwise 503 `admission_expired`, zero writes.
10. Delayed commit: the `effect` gate passes, then the commit stalls for
    5 seconds on a held SQLite lock. The account is disabled during the
    stall. The write commits; the `disclosure` check denies; the response is
    403 `result_withheld` with no code. The pending code exists, and a later
    reissue invalidates it. Repeat with the `disclosure` check timing out:
    503 `result_withheld`. Neither case retries.
11. Native device revoked: as 9, for that device only.
12. Administrator role removed: a future Auth-owned test fixture sets
    `is_admin` false for an active user with a live device. Checks then deny
    `not_permitted`, with the phases of 9. Do not substitute a member
    disable, which changes `active` instead.
13. Share sender disabled: the sender's device request after the commit is
    refused. A pending code fails to redeem. Management issue returns
    `not_available`. A code whose `disclosure` allow arrives after the
    disable is withheld.
14. Auth disable alone: the user's Share device still sends. This shows the
    documented limit.
15. Auth outage, timeout over 2000 ms, HTTP 500, a redirect, malformed JSON,
    an unknown field or reason, a wrong `request_id`, an allow with a
    missing identity field, and `unknown_operation`, each at the
    `admission` or `effect` phase: 503 and zero business writes.
16. Enrolment code response dropped: no automatic retry. Reissue invalidates
    the first code; the first fails to redeem and the second works once. If
    the first was redeemed before reissue, its device remains and appears in
    the device list.
17. Two concurrent issues for one sender, one from the CLI: one pending code
    afterwards.
18. Early outcomes: the account is disabled while a preparation stalls on
    an unknown sender; the error disclosure denies and the reply is 403
    `account_disabled`, not `not_available`. Auth is unavailable at that
    point: 503 `admission_unavailable`. A preparation that stalls past the
    budget after the error disclosure: 503 `admission_expired`. The same
    applies to `sender_unlinked` and to a rollback for a link mismatch.
19. `already_linked` after the target Auth user is disabled during the
    transaction: the canonical `disclosure` denies `target_user_inactive`;
    no sender ID is returned and no row is written.
20. Error-disclosure misuse: Auth denies `invalid_target` for an
    `operation_error` target in the `admission` or `effect` phase, with an
    `id` other than the bound Share installation, or with `auth_user_id`.
    An error disclosure by a principal without the operation's role is
    denied `not_permitted`. A Share build that sends a code, ID, list or
    readiness data under an error-disclosure allow fails its test.
21. Future CLI `enrol` without `--secret-fd`, with descriptor 1, or with a
    regular file or terminal: refused, no code row. With a pipe: the code
    reaches only the pipe; standard output and error do not contain it.
22. Synthetic verification with the account disabled during the run: the
    run's synthetic effects remain; the `disclosure` check denies and the
    result is withheld.
23. Admin shows a sender list, then the user signs out or the origin
    changes: the list and pending results are discarded; a late response is
    ignored.
24. Offboarding with Share unavailable: Auth disable succeeds and status
    stays "Share pending" with no completion claim.
25. Auth restored from an older backup: the check API stays off until the
    operator establishes current authority; Share returns 503 meanwhile.

## Installation and evidence

The operator binds a Share installation to one firm, its private HTTPS
management origin, and its separate public HTTPS recipient origin. Admin
obtains the public origin from the authorized installation record. It does
not infer the private origin from a recipient URL. Keep the existing Share
sender device origin, enrolment code and device credentials distinct from
the staff management credential.

Only allowlisted recipient routes reach the public edge. The current
Share Caddy configuration forwards to the backend, so the management
surface needs a private listener or an explicit routing separation before
it is mounted. Verify the deployed topology with a test that sends the
public origin every new management route and observes rejection. Staff
credentials stay on the configured private HTTPS origin, with redirects
disabled. DNS and certificate issuance remain operator tasks.

Use `share_installation_id`, `auth_installation_id`, `recipient_origin`
and the immutable deployed `bundle_id` to scope verification results. An
origin or bundle change invalidates prior verification until rechecked.
Return the service observation time and whether the owning process can use
its storage. Report storage as unverified when the process cannot
substantiate it. Use separate evidence observations for successful backup
and verified restore, each with its own timestamp and source. Return no
filesystem paths, connection strings, recipient links or operational
secrets.

Public HTTPS verification, private service readiness, recipient completion,
and recovery prove different facts. A successful connection does not mark
Share ready to send. The lawyer must complete the approved synthetic
send-and-open check for that installation. The fixture cannot qualify a
real installation. For a real authorized test, the server can confirm
receipt/completion and the test client can compare the received bytes.
Keep the synthetic link and contents out of audit and acceptance evidence.
The operator approved an allowance exemption on 2026-12-14 for this built-in,
service-controlled verification only. Normal Share creations count even when
their contents are synthetic; a caller-supplied test flag cannot grant the
exemption.

The service generates the test content and ephemeral device itself. The
effect check gates its first storage transaction; the temporary device is
bound to one random share and is never exposed to the caller. After recipient
completion and byte comparison, the service attempts cleanup and reports
whether cleanup completed. A sweeper removes an interrupted run after its
short-lived credential expires. An unverifiable plan still blocks the check.
The response contains the installation IDs, recipient origin, bundle ID,
observation time, recipient result, storage observation and cleanup status;
it never includes the content, link or credentials. The bundle ID is a
SHA-256 digest of the running service executable and loaded viewer files.
The client compares a later, authorized context read with this binding and
discards the observation when it changes or can no longer be checked. This
test exercises the recipient API and byte comparison, not a browser's viewer.

## Approved values

The operator approved Option A and the following three items on
2026-12-14, after confirming consistency with the agreed decisions.
This approves the design; implementation remains pending.

- [x] **Audience.** Share uses `linchpin:share:management`. The AI audience
      `linchpin:ai:management` is shown only as an example registration; its
      owner approves it and its operations and policy under #189.
- [x] **Policy and timing profile.**
      - Policy: the `share.*` operation names in the
        [matrix](#operation-matrix); `policy_version` 1 requires an active
        firm administrator for each.
      - Timing: 2000 ms RPC timeout per check; admission budget 2000 ms
        from each `effect` or `disclosure` check send to its gate, on Share's
        monotonic clock; phases `admission`, `effect` and `disclosure`, so
        reads make at least two checks and mutations and synthetic
        verification at least three; zero cached allows; delegated credential expiry 300 seconds, capped
        by the device family; enrolment code TTL unchanged at 900 seconds with at most one
        pending code per sender.
      - Protocol constants: `POST /native/delegate`,
        `POST /internal/v1/admission/check`, protocol `version` 1, 4096-byte
        bodies, 256-bit delegated and service credentials, at most two live
        service credentials per binding, ID formats `lpa_`/`lps_` plus 32
        lowercase hex characters, routes under `/manage/v1/`, error
        disclosure target `operation_error` limited to the codes
        `not_available` and `sender_unlinked`, CLI `--secret-fd`.
- [x] **Documented limits.** The race bound and its exclusions in
      [commit and disclosure boundary](#commit-and-disclosure-boundary); the
      limits in [revocation and offboarding](#revocation-and-offboarding),
      including that Auth disable does not stop Share sender devices and that
      recipient access to sent shares ends only at expiry; the Share-first
      offboarding with pending states; `result_withheld` after a committed
      effect; and the CLI requirements in
      [enrolment codes](#enrolment-codes), with the current stdout CLI
      unqualified until they land.

Follow-up owner decisions, outside this approval: retention of the Share
sender email column, the explicit relink operation, and the operations
source of backup and restore evidence.

## Installation-scoped native administration (local proposal)

For #257, Share additionally serves the same sender and device operations under
`/manage/v2/installations/{share_installation_id}/...`, with the remainder of
each path matching the v1 route. Before routing an operation, Share performs a
fresh `share.sender.list` admission check and compares the path installation
ID with its persisted binding. A mismatch receives `not_available` only after
an error-disclosure check and cannot reach the business operation. An older
service has no v2 route and cannot accept these writes. The v1 routes remain
available for existing clients and retain their existing authorization.
The v2 device list also includes the enrolled device name and creation time,
so an administrator can identify the device before revocation; v1 responses
are unchanged.

The operator provisions a binding once with `share-server admin --db FILE
management bind --share-installation LPS_ID --auth-installation LPA_ID`.
The firm key is the Auth-owned single firm. Repeating the same binding is a
no-op; a different binding, multiple rows, or linked sender history without a
binding requires reconciliation and is refused. This does not migrate a clone
or restore, and does not create service credentials.

Auth additionally provides `GET /native/admin/users?after=ID`: a paginated
active-firm directory, containing only ID, display name and email. Auth checks
the native device and current administrator role in the same transaction as
the read. The response is `no-store`; the client rechecks its session and
issuer before exposing results. Non-administrators receive `not_permitted`.
The directory is for selecting an existing Auth member; it grants no Share
permission and creates no member.
