# Private staff identity pilot

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

Specification for the shared staff identity pilot. It implements the first
deployable part of [ADR 0012](adr/linchpin/0012-staff-sign-in-and-private-network.md)
for one firm deployment. The current deliverable is issues #181–#185: the Gate A
private-browser pilot only. The desktop loopback flow, device tokens, refresh
rotation, PKCE and native clients are deferred to issue #186; their specification
is retained below, marked deferred, and does not authorize Sign or Share desktop
use until that slice passes.

## Objective

A firm can create its first administrator locally, then let staff sign in on a
private browser site with an emailed code or a passkey. Authorized staff manage
firm membership. A disabled user immediately loses web-session and API access.

The pilot proves identity before product integration:

1. local one-time firm bootstrap;
2. private browser account setup, sign-in and recovery;
3. membership administration and disablement;
4. passkey registration, sign-in and removal;
5. *(deferred — issue #186)* one native client obtains and revokes a device
   credential through the system browser and a protected loopback callback.

The browser pilot (steps 1–4) is sufficient for account management and is the
current deliverable. Desktop Sign or Share use is prohibited until the deferred
step 5 (issue #186) is complete and accepted.

## Scope and boundaries

### In scope

- One firm per identity deployment.
- One-time local command that atomically creates the firm and first active
  administrator. It refuses if any administrator exists.
- Private browser pages for sign-in, emailed-code recovery, account setup and
  passkey management.
- Admin membership actions: create, disable, re-enable and remove a user's
  passkeys.
- Email-code and passkey authentication, including active-membership checks.
- Browser sessions, session revocation and security audit events. Device
  credentials and device revocation belong to the deferred desktop slice
  (issue #186).
- Native desktop proof in one client: system-browser launch, loopback callback,
  code exchange, OS-protected credential storage, sign-out and revocation
  *(deferred — issue #186; specification retained below)*.

### Out of scope

- Native firm-administration workspace design or implementation.
- Sign's and Share's adoption, Share credential migration, and replacing
  `SIGNING_CALLER_TOKEN` in this pilot.
- Public recipient routes, recipient authentication or a public reverse proxy.
- OAuth/OIDC server behaviour, third-party clients, public registration,
  federated identity, password login, offline login, or multi-firm tenancy.
- The desktop loopback flow, device credentials, refresh/PKCE bindings and
  native clients as implementation steps: deferred to issue #186, not dropped.
- Email-provider procurement and production delivery authorization. The pilot
  transport is an operator-controlled local sendmail-compatible executable that
  receives the message on standard input, run without a shell (see
  Configuration); no provider transport is implemented, and production delivery
  is not qualified in this pilot.

### Non-negotiable security rules

- Staff, auth and membership routes are private-network-only. TLS terminates at
  the firm's private reverse proxy and the service listener is loopback-only by
  default. Startup rejects a public bind unless an explicit, documented
  emergency override is supplied.
- Private-network identity headers and source addresses never authenticate or
  authorize a person.
- Email-code verification establishes control of an inbox, not firm membership
  or product permission. The identity service checks that the user is active;
  each product retains authorization.
- Staff cannot register themselves. Only an authorized firm administrator can
  create or re-enable a user.
- When the firm enables `passkey_required_for_new_device`, users who have ever
  registered a passkey must use a passkey or fresh email proof plus a valid
  single-use administrator recovery authorization. Record prior registration
  regardless of the setting at that time; removing the last passkey does not
  clear it. Users who never registered a passkey may still sign in by email.
  Recovery authorization is consumed atomically on successful session creation
  and is audit-recorded.
- No secrets, code values, access tokens, refresh tokens, passkey challenges or
  personally identifying request contents enter logs, fixtures or source.

## Domain model

- **Firm:** One identity-service deployment's organization. Bootstrap creates
  exactly one.
- **User:** A staff person identified by an email address within the firm. A
  user is active or disabled.
- **Administrator:** An active user allowed to manage membership and identity
  recovery actions. Product authorization remains separate.
- **Browser session:** Server-side revocable authenticated browser state bound
  to a user. It grants no product permission by itself.
- **Device:** A named desktop installation holding a revocable credential. It
  belongs to one user. *(Deferred to issue #186 with the desktop slice.)*
- **Device credential:** Rotatable access and refresh credentials for a device.
  Server stores only token hashes and can revoke them by device or user.
  *(Deferred to issue #186.)*
- **New device (browser pilot):** Every new authenticated browser session is
  treated as a new device. Existing authenticated sessions continue until their
  normal expiry or revocation. There is no remembered-device bypass.
- **Email challenge:** Short-lived, single-use proof that a user controls an
  email inbox. It is scoped to one sign-in or recovery transaction: a random,
  browser-bound transaction to which the code hash is bound. Single use is
  enforced by atomic conditional consumption of that transaction, not by global
  uniqueness of the code hash.
- **Passkey:** A WebAuthn credential bound to the configured RP ID and one user.
  It is registered only from an authenticated browser session.
- **Recovery:** Restoring access after a lost device or renamed RP ID using an
  emailed code and, when the new-device requirement is established for the user,
  a single-use, 15-minute administrator recovery authorization consumed
  atomically on successful new-session creation. A renamed RP ID invalidates
  passkeys but
  does not change firm membership.

State relations:

```text
Firm 1 ── * User 1 ── * BrowserSession
                 ├── * Passkey
                 ├── * Device 1 ── * DeviceCredential family   (deferred, issue #186)
                 └── * AuditEvent
```

A disabled user has no valid browser sessions, devices, credentials or pending
email, passkey or recovery transactions. Disablement revokes them atomically
with the user state change. It retains registered passkeys but they cannot
authenticate while the user is disabled; re-enablement does not restore revoked
sessions, devices or pending transactions.

## Architecture and interfaces

### Service boundary

Implement one independently runnable, Rust-only identity service under
`services/auth/`. It owns identity storage, browser pages, browser sessions,
passkey ceremonies, emailed-code transactions, device authorization and audit
events. It exposes no general OAuth/OIDC protocol.

Products consume a narrow, versioned internal verification contract later. They
must receive only a verified active principal and credential/device identifier;
they retain product role and resource authorization. Do not make Sign or Share
depend on this service in the pilot.

### Configuration

The service loads and validates at startup:

- `server_address`: stable private hostname. No machine hostname as passkey RP
  ID.
- `rp_id`: domain suffix compatible with `server_address`; stable across server
  replacement.
- `allowed_origins`: exact HTTPS origins for browser requests and WebAuthn.
- `tls`: TLS terminates at the operator's private reverse proxy in front of the
  service (e.g. `tailscale serve`); the proxy presents the browser-trusted
  certificate for the configured hostname. The service never serves the public
  internet directly.
- `bind_address`: loopback listener by default. A non-loopback private bind is an
  explicit deployment choice; public exposure is rejected unless an explicit,
  documented emergency override is supplied.
- `data_directory`: private service state directory with restrictive permissions.
- `email_delivery`: either `{ "executable": "/abs/path" }`, an
  operator-controlled local sendmail-compatible executable that receives the
  message on standard input (the service runs it directly, without a shell), or
  `{ "smtp": { ... } }`, SMTP submission with the same fields and rules as
  linchpin-app `sign.mail` (#375; see `deploy/app/README.md`). The SMTP
  password is read from an absolute `password_file` at start-up and never
  appears in the configuration. The SMTP form is an operator option; the
  recommended Auth setting stays the Linchpin relay (`firm-sendmail`, #377).

Configuration validation fails before serving requests. The explicit public-bind
override, if retained after design review, must generate a high-severity audit
event and cannot silently enable public staff routes.

### Bootstrap command

`auth-server bootstrap --data-dir DIR --admin-email EMAIL --admin-name NAME`

The command:

1. opens the same private store as the service;
2. atomically creates the firm and one active administrator;
3. records a bootstrap audit event without credentials or code values;
4. refuses if a firm or administrator already exists;
5. never starts an HTTP listener and never accepts bootstrap data from HTTP.

The command is local-host operational tooling. Deployment documentation must
require an operator-controlled terminal and must not put its arguments in shell
history or persistent process configuration.

The service refuses to disable or remove the last active administrator. The
membership transaction enforces that invariant, including concurrent requests;
bootstrap is not an account-recovery mechanism.

### Browser flows

#### Email-code sign-in and recovery

1. User submits email on private browser page.
2. Service creates a short-lived transaction — a random, browser-bound
   identifier with its own short-lived pre-auth CSRF token — and sends a
   single-use code only if the user is active. Public response does not reveal
   membership state.
3. User submits code. The service applies expiry and the aggregate per-transaction
   attempt limit (a resend invalidates the earlier code without resetting the
   attempt count), consumes a successful code atomically — one conditional update
   scoped to the transaction row the code hash is bound to — confirms active
   status again, and creates a browser session.
4. A disabled or removed user fails even if they possess an unexpired code.
5. When the firm enables `passkey_required_for_new_device`, a user who has ever
   registered a passkey cannot create a new session using an emailed code alone.
   They sign in with a passkey instead, or with fresh email proof and a valid
   single-use administrator recovery authorization. The setting defaults off;
   users without prior passkey registration remain eligible for email sign-in.
6. Every successful sign-in that creates a new browser session — emailed code
   or passkey — queues a "new device signed in" notice atomically with the
   session. Delivery retries independently and records failure honestly. The
   notice names the time but contains no authenticating content.

Browser session IDs are random, opaque server-side values. The service sends
them only in `Secure`, `HttpOnly` cookies with an explicit `SameSite` policy,
and rotates the session identifier after successful authentication. Every
state-changing browser request, including membership and passkey management,
requires same-origin validation and a per-session CSRF token. Login start and
code verification use a short-lived pre-auth transaction — a random identifier
bound to browser state, carrying its own short-lived pre-auth CSRF token checked
with the same same-origin rule — rather than accepting a cross-site mutation.

#### Passkey registration and sign-in

1. Authenticated active user begins registration; service stores an
   origin/RP-bound short-lived challenge in server state.
2. Browser invokes WebAuthn and service verifies attestation/assertion against
   configured RP ID and allowed origin.
3. Service binds credential to the user and records an audit event.
4. Passkey sign-in confirms user is still active before creating a browser
   session, and satisfies the `passkey_required_for_new_device` requirement for
   a new browser session.

Registration is never granted by an emailed code alone outside an authenticated
browser session. Administrators can remove passkeys and can grant a single-use,
15-minute recovery authorization for the user's next new-session sign-in; removal
of the user's last passkey does not silently clear an established new-device
requirement; removal and recovery grants are audit-recorded administrator
actions, and removal revokes no other credentials unless the user or
administrator requests it.

### Desktop authorization flow

**Deferred — issue #186.** This section is the retained desktop specification;
it is not an implementation step or browser acceptance requirement of the
current deliverable.

The desktop slice defines one implementation path, not a reusable OAuth server:

1. Client creates a random `state`, PKCE verifier/challenge and loopback
   listener on `127.0.0.1` or `[::1]` using an ephemeral port.
2. Client opens the exact private browser authorization URL containing its
   loopback return URI, `state` and challenge.
3. Browser completes existing email-code or passkey sign-in.
4. Service accepts only literal loopback return URIs on any port, issues a
   short-lived (~120 seconds), single-use authorization code bound to state,
   verifier challenge, user and return URI, then redirects there.
5. Listener rejects unrelated/invalid requests without consuming the flow. It
   validates `state`, accepts one valid callback, then closes; timeout produces
   a distinct user-visible error.
6. Client exchanges the code and verifier over TLS. Service verifies each
   binding, creates device and credential family, and returns credentials once.
7. Client stores its refresh credential only using supported OS-protected
   storage. Sign-out removes local material and revokes that device remotely.

The service rejects code replay, expired code, wrong verifier, wrong state,
non-loopback return URI and disabled user. Device/user revocation makes access
and refresh credentials unusable immediately.

### Errors and audit

Browser-facing failures are stable, generic and do not reveal whether an email
belongs to a firm. Policy-specific failures (a passkey or recovery authorization
is required) are returned only after the emailed code has proven inbox control;
before that, responses stay generic and identical for unknown and disabled
users. Desktop has distinct states for unreachable private network, rejected
sign-in, disabled account, invalid callback and expired/cancelled flow.

Record security-relevant events: bootstrap, user created/disabled/re-enabled,
administrator action, code issued/verified/rate-limited, passkey added/removed,
recovery authorization granted/consumed, new-device notice sent,
session/device created/revoked, desktop exchange succeeded/failed, and public
bind override. Retain actor, subject, device/session identifiers, timestamp and
safe outcome metadata. Never record credential, code, token, challenge or
document data.

## Storage and revocation invariants

- Hash bearer credentials before persistence. HMAC email codes with their
  transaction identifier and a persistent owner-only key held outside SQLite,
  loaded only at runtime. Back up that key within the encrypted storage boundary;
  a copied database alone cannot enumerate the 10⁸ code space offline. Use
  constant-time comparison where a presented secret is checked.
- Database uniqueness, not check-then-insert logic, enforces bootstrap-once,
  credential identifiers and passkey credential IDs. One-use email codes are
  enforced by atomic conditional consumption scoped to the code's random,
  browser-bound transaction row — the code hash is bound to that transaction —
  not by global uniqueness of the 8-digit code hash.
- Every authorization check observes current user and device revocation state;
  cache entries may not extend a revoked credential's validity.
- User disablement transaction revokes browser sessions and every pending
  email-code, passkey and recovery transaction (and, once implemented, every
  device credential family). It must win against concurrent refresh or code
  exchange; it retains passkeys, which remain unusable until re-enablement;
  re-enablement restores none of the revoked state.
- Refresh rotation permits only the repository-approved narrow retry grace
  behaviour when a response is lost; replay outside it revokes the device.
  *(Deferred with the desktop slice, issue #186.)*
- Clock-derived expiry decisions use server time. Tests inject time rather than
  sleeping.
- A restored backup invalidates browser sessions, pending challenges and
  recovery grants, so state consumed after the backup was taken cannot
  resurrect.

## Technology and repository conventions

- Rust only, no `unsafe`, no webview and no handwritten desktop JavaScript.
- Reuse existing workspace conventions: Axum/Tokio for private HTTP handling,
  SQLite/Rusqlite for single-deployment durable state, `zeroize` for transient
  secrets and existing Share credential semantics where they fit.
- The WebAuthn crate is `webauthn-rs` (MPL-2.0). `standards/licences.md` permits
  `MPL-2.0` for third-party dependencies used unmodified (verified 2026-12-13).
  The plan qualifies the Linux candidate graph; before adding it, recheck the
  actual locked transitive dependency licences against the
  licences.md allowlist, keep the crate unmodified, record its licence and
  notice, and pin the exact version in the implementation PR. No custom WebAuthn
  crypto is in scope. Do not copy code from referenced projects.
- UI changes use engine commands/theme/accessibility rules where a native client
  is changed. Browser pages are server-owned and may use minimal WebAuthn
  JavaScript; record this Rule 11 departure in their implementing PR.

## Verification strategy

Use synthetic users, a fake in-process email sink for tests (no live send) and
test WebAuthn fixtures. No
client records, production mail or production credentials.

- **Bootstrap:** First command creates firm/admin; second fails without mutation;
  concurrent bootstrap leaves exactly one admin.
- **Membership:** Admin can create, disable and re-enable a user. A disabled
  user cannot create a session or use an existing browser credential (or, once
  implemented, refresh or use a device credential). Disablement retains
  passkeys; re-enablement does not restore browser sessions, devices or pending
  transactions. The last active admin cannot be disabled or removed, including
  under concurrent requests.
- **Email code:** Unknown/disabled email response is indistinguishable until
  inbox proof; expiry, transaction-aggregate attempt limit, resend invalidation
  without resetting attempts, atomic transaction-scoped one-use and the
  new-device recovery policy are covered.
- **Passkeys:** Exact origin/RP validation; registered credential signs in;
  removed credential fails (last-passkey removal does not clear an established
  new-device requirement); disabled user fails; rename recovery follows the
  emailed-code flow and requires passkey re-registration.
- **Browser sessions:** Sign-out/revocation invalidates session; no endpoint
  grants product authorization from identity alone. Cookies are Secure and
  HttpOnly, session IDs rotate after authentication, and cross-origin/invalid
  CSRF state-changing requests fail without mutation.
- **Desktop flow** *(deferred — issue #186)*: Reject non-loopback URI, wrong
  state/verifier, replay and expiry; stray callback does not consume flow; valid
  callback creates one device; sign-out/revocation removes access.
- **Exposure:** Unsafe bind/configuration refuses startup; network headers
  cannot authorize; public override is explicit and audited.
- **Persistence:** Restart preserves revocation and one-use/expiry results; a
  restored backup invalidates sessions, pending challenges and recovery grants;
  no secret appears in logs or persisted audit fields.

Focused commands will be added with the service. Each implementation PR runs:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo check -p linchpin-share-workflow --target wasm32-unknown-unknown --locked
cargo check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked
```

Run the applicable WASM check when changed code is shared with that target.
Use browser/runtime tests for WebAuthn and callback flows only once their
supporting executable exists; unit tests must remain deterministic. Email
delivery runs through the pilot's sendmail-compatible transport (see
Configuration); no provider transport is implemented and production delivery is
not qualified. Browser/runtime WebAuthn qualification remains
unresolved until that executable exists.

## Acceptance gates

### Gate A — private browser identity pilot

- [ ] Operator can bootstrap exactly one firm and first admin locally.
- [ ] Authorized admin can create, disable and re-enable staff; disabling cuts
      off every existing browser session and pending email, passkey and
      recovery transaction immediately.
- [ ] Active staff can sign in and recover by emailed code without membership
      disclosure or code reuse.
- [ ] Active staff can register, use and remove passkeys under exact RP/origin
      checks; removing the last passkey does not clear an established
      new-device requirement.
- [ ] RP-ID rename recovery uses an emailed code and passkeys cannot be used
      until re-registered; when `passkey_required_for_new_device` is
      established, recovery requires a single-use administrator recovery
      authorization, consumed atomically on the successful new session.
- [ ] With the setting enabled, an emailed code cannot create a new browser
      session without a passkey or a consumed single-use recovery
      authorization; every new browser-session sign-in sends the user a notice;
      policy-specific errors appear only after inbox proof.
- [ ] Service refuses unsafe exposure and records auditable security events.

### Gate B — desktop use eligibility *(deferred — issue #186)*

Not an implementation step or browser acceptance requirement of the current
deliverable; retained as the deferred desktop slice's gate.

- [ ] One supported native client completes system-browser plus loopback sign-in.
- [ ] Callback, state, PKCE, return URI and authorization-code bindings are
      tested against replay and injection.
- [ ] Credential storage uses OS protection; sign-out and remote revocation
      remove desktop access.
- [ ] Private-network outage, disabled account, rejected sign-in and callback
      expiry have distinct user-facing errors.

Gate B is required before staff use Sign or Share on desktop. Neither gate
authorizes production deployment, live email delivery or product integration;
those require their own qualified release decisions.

## Deferred decisions and implementation gates

1. Confirm first supported native client and platforms for Gate B. The initial
   implementation must not claim cross-platform credential storage before it is
   proven.
2. WebAuthn library selection: `webauthn-rs 0.6.3` is the candidate. The
   published `standards/licences.md` explicitly permits `MPL-2.0` for
   third-party dependencies used unmodified (verified 2026-12-13), so the
   earlier licence blocker is resolved; no custom WebAuthn crypto is
   contemplated. Remaining before adding the crate: transitive dependency
   licence qualification and source/notice obligations, per
   [the implementation plan](plans/auth-browser-pilot.md) D5, recorded in the
   implementation PR.
3. Email-code thresholds, session lifetimes and the new-device policy are
   security parameters, decided conservatively in
   [the implementation plan](plans/auth-browser-pilot.md); changes require an
   ADR-level record.
4. Encrypted-at-rest, backup and retention expectations are decided in
   [the implementation plan](plans/auth-browser-pilot.md).
5. Define later product-principal verification interface before Sign or Share
   adoption. Keep it out of this pilot's code until a consumer exists.
   *(Deferred with the desktop slice, issue #186.)*
