# Auth browser pilot — implementation plan

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

Planning record for issues #181–#185 (Gate A browser pilot). Turns accepted
[ADR 0012](../adr/linchpin/0012-staff-sign-in-and-private-network.md) and
[docs/auth-identity-pilot-draft.md](../auth-identity-pilot-draft.md) into decisions and an
implementation order. No code ships from this plan. The draft specification remains the
behavioural spec; the accepted ADR governs any conflict.

## Integration baseline — 2026-12-13

This refresh uses `origin/linchpin-apps-dev` at `897db340b` (merged Admin
workspace, #192). Here “dev” means that extracted Sign/Share integration branch,
not monorepo `origin/dev` at `f01177f25`. The auth worktree remains based on
`e36a69987`, with #181 committed as `20b91e05e`; this plan update does not merge
or rebase it. Before #182 changes shared manifests, synchronize the feature
branch with the integration base through a separately explicit branch update.

Changes since the original auth base:

- **Admin exists:** `apps/admin` is registered as `linchpin-admin`, with six
  task destinations, a setup checklist and native/headless availability views.
  Its checks are synthetic; the default makes no network request. Staff sign-in,
  protected management and backup verification remain unavailable. Do not rebuild
  this workspace or describe it as documentation-only.
- **Shared native presentation exists:** `crates/linchpin-workspace` owns Unified
  placement, pane chrome, rails, responsive measurements and focus helpers;
  `crates/linchpin-theme` owns shared theme configuration. Sign and Admin consume
  both. Admin owns task selection, pane open/closed state, service calls and task
  content. Reuse these crates for future native integration, not Sign internals.
- **Share advanced:** `apps/share` has its compose model; `crates/share-client`
  has device, upload and recipient-open bridges; `services/share` has viewer
  serving. These do not establish shared staff identity. Preserve Share's
  existing credential and recipient contracts; their migration stays deferred.
- **Auth contract unchanged:** accepted ADR 0012 and the Auth README (now at
  `services/auth/README.md`) have
  no changes across this baseline range. No auth runtime exists on the reviewed
  integration base. #182 still owns its first service registration.

Source records at `897db340b`: `apps/admin/README.md`,
`apps/admin/service-availability.md`, `apps/admin/verification.md`,
`crates/linchpin-workspace/README.md` and root `Cargo.toml`. The combined guide
`linchpin/docs/apps-development.md` still calls Admin documentation-only; that
sentence is stale relative to the registered package and implementation.
Upstream verification records are reported evidence, not checks rerun for this
plan refresh.

## Contract

The current deliverable is issues #181–#185: the Gate A private-browser pilot
only. The desktop loopback flow, device tokens, refresh rotation, PKCE and
native clients are deferred to issue #186; they are not implementation steps or
browser acceptance requirements here. The draft keeps their specification,
marked deferred.

The pilot delivers, in this dependency order, each step self-contained and testable:

1. **Service skeleton.** Rust-only `services/auth/` binary: configuration load and
   validation, private-bind refusal on public exposure, audit-event store. No auth yet.
2. **Identity storage.** SQLite state under `data_directory` with the storage invariants
   from the draft (keyed hashing of codes, atomic transaction-scoped one-use
   consumption, revocation-current checks).
3. **Bootstrap command.** `auth-server bootstrap` as specified: atomic firm + first admin,
   refuses twice, never listens.
4. **Email-code challenge, sessions, CSRF.** Challenge issuance/verification with the
   security parameters in D1, browser sessions with the lifetimes in D2, cookie,
   pre-auth and same-origin CSRF rules in D4, indistinguishable unknown/disabled
   responses until inbox proof.
5. **Membership administration.** Create, disable, re-enable, last-active-admin invariant;
   the disablement transaction revokes sessions and all pending email, passkey and
   recovery transactions atomically; re-enable restores none.
6. **Passkeys.** Registration and sign-in with exact RP/origin checks. The earlier
   licence blocker is resolved (D5): qualify the crate's transitive dependency
   licences and record notice obligations before adding it.
7. **New-device policy and notice.** Optional `passkey_required_for_new_device` firm
   setting, single-use administrator recovery authorization, new-device notification
   (ADR 0012 §1), per D6 — browser-only, without deferred desktop tokens.

**Deferred to issue #186:** the desktop loopback flow (system-browser launch,
loopback callback, state/PKCE/return-URI bindings, ~120 s single-use authorization
code, device credential family, OS storage, rotation and revocation) and Gate B
desktop acceptance, per the draft's deferred desktop specification.

Each issue is completed, reviewed, verified and committed locally before the
next starts. GLM owns bounded initial implementation; the orchestrator owns
review, fixes and verification. One owner controls each shared surface:

- **State:** all identity state — firm, users, browser sessions, email
  challenges, passkeys, recovery authorizations, audit events — lives in the one
  SQLite store owned by `services/auth`. No other crate reads or writes it.
- **Migrations:** the `services/auth` migrations module is the only place schema
  changes are defined. Step 1 establishes it; later steps add migrations there,
  never ad-hoc DDL.
- **Manifest:** the root workspace manifest gains `services/auth` exactly once in
  #182; later dependency edits stay inside `services/auth/Cargo.toml` unless a
  shared workspace dependency is required. One owner updates Cargo.lock. Preserve
  the integration base's Admin, Share, Sign, theme, shell and client members,
  preview-workspace exclusion, Rust 1.95 floor and pinned Craft/egui/winit patches.
  Do not regenerate the workspace from this worktree's older manifest.
- **Routes:** one router module owns every browser route. #182 establishes it;
  later issues add handlers there without alternate entry points.

Transaction boundaries — each operation is exactly one SQLite transaction that
commits or rolls back whole; none spans a request boundary beyond it:

- Bootstrap: firm + administrator + audit event.
- Code verification: conditional consume of the challenge transaction row + new
  browser session + audit event.
- Disablement: user state + revoke sessions + invalidate pending email
  challenges, passkey ceremonies and recovery authorizations + audit event.
- Recovery authorization use: conditional consume of the authorization row
  inside the same sign-in transaction that creates the session.
- Re-enablement: user state + audit event only; restores nothing.

**Issue sequence: #181** (contract only) → **#182** (steps 1–3) → **#183**
(step 4) → **#184** (step 5) → **#185** (steps 6–7). Finish, verify and commit
each issue before starting the next. #184 tests disablement, pending-state
revocation and re-enablement; #185 tests passkey policy, removal and integration
with #184 revocation.

## Decisions

These are security parameters, not UI settings. Changing one later requires an ADR-level
record, mirroring the draft's open-decision note.

### D1 — Email challenge (emailed code) parameters

| Parameter | Value | Rationale |
| --- | --- | --- |
| Code entropy | 8 decimal digits (~26.6 bits), CSPRNG (`getrandom`) | With the attempt cap below, 5 guesses against 10⁸ possibilities leave ≈ 5×10⁻⁸ success probability; conservative for a private-network surface without needing a long code that hurts entry on a TV/phone keyboard. |
| Code expiry | 10 minutes | Long enough for mail latency; limits a code stolen from a mailbox. |
| Code hashing | Keyed hash (HMAC) with a protected key outside SQLite, computed over the code and its transaction identifier | An unkeyed hash would let a copied database enumerate the 10⁸ code space offline; binding the transaction id stops a code value being replayed against another transaction. |
| Single use | Yes — atomic conditional consumption scoped to the transaction: the code hash is bound to a random, browser-bound transaction row and a successful verify marks it consumed in one conditional update; not global uniqueness of an 8-digit code hash | Draft invariant, corrected; consumption cannot race or replay. |
| Attempts | Max 5 failed verifications per transaction, aggregate across resends; exhausting them kills the transaction | Brute-force bound: 5/10⁸ ≈ 5×10⁻⁸ per transaction. |
| Codes per transaction | Max 3 issued; a resend invalidates the earlier code without resetting the aggregate attempt count; resend cooldown 60 s; transaction expiry 30 min | Bounds a stuck or flooded flow; resending cannot extend the guessing budget. |
| Issuance rate limits | Per email address: 6 codes/hour (3 until 2026-12-26; raised for the pilot, review after it) and 10/24 h. Per client IP: 10/hour, with a 16× subnet limit per IPv4 /24 and IPv6 /48 (the share-service §6.2 convention) | Caps mailbox bombing and guessing from one host or block. Addresses are private-network addresses, which ADR 0012 §4 allows as limiter keys. |
| Unknown/disabled user | Identical response and identical limiter treatment | No membership disclosure (draft). |

The documented limiter is single-replica (apps/auth README reuse table); the deployment
model is one firm, one server, so this is accepted and recorded as a limitation.

### D2 — Session and credential lifetimes

| Token | Lifetime |
| --- | --- |
| Browser session | 12-hour absolute TTL, 30-minute idle timeout, server-side revocable; session ID rotates on authentication (draft) |
| Administrator recovery authorization | Single-use, 15 minutes, consumed atomically on successful new-session creation; requires fresh inbox proof in the same sign-in transaction (D6) |
| Desktop access token | 10 minutes *(deferred — issue 186)* |
| Desktop refresh credential | Rotation with the draft's narrow retry grace; reuse outside it revokes the device; 30-day refresh expiry capped by a 90-day family lifetime; 30-second retry grace, matching Share *(deferred — issue 186)* |
| Desktop authorization code | Single-use, ~120 s, loopback-only (fixed by ADR 0012 §2, unchanged) *(deferred — issue 186)* |

### D3 — Storage, backup, retention

- **Storage.** SQLite (bundled SQLite via `rusqlite`) in `data_directory` with
  owner-only permissions. Browser session IDs are stored only as hashes; codes
  use transaction-bound HMAC (D1). The HMAC key is generated once, stored in an
  owner-only file outside SQLite, and loaded on restart. Back it up with the
  database, under the same operator-managed volume encryption; loss of the key
  invalidates pending codes, not firm membership. Transient secrets use `zeroize`.
  The pilot implements no at-rest crypto of its own. Record volume-encryption
  requirements (LUKS/BitLocker/FileVault) in deployment documentation.
  Backups are operator-run, SQLite-consistent copies into that same encrypted boundary:
  the SQLite online backup API (or an equivalent consistent snapshot), or a copy taken
  with the service stopped — never a live raw file copy of a WAL-mode database, which
  can tear. Restore must be exercised before the deployment is considered backed up,
  and a restored database must be followed by an invalidation step that revokes every
  browser session, pending email-code/passkey transaction and recovery authorization,
  so nothing consumed after the backup was taken resurrects.
- **Retention.** Audit events: retain one year, then operator export-and-purge;
  no automatic destructive purge in Gate A. Expired email challenges are purgeable
  after 24 hours; revoked browser sessions remain for the audit window. Passkeys
  remain while the user exists, until authorized removal. Desktop credential
  retention is deferred to #186.

### D4 — Configuration and CSRF rules

- Configuration stays read-only while serving; a change means restart plus an audit
  event. Validation order and keys are as the draft lists (`server_address`, `rp_id`,
  `allowed_origins`, `tls`, `bind_address`, `data_directory`, `email_delivery`).
- TLS terminates at the operator's private reverse proxy in front of the service
  (ADR 0012 §3, e.g. `tailscale serve`); `allowed_origins` are the exact HTTPS
  origins that proxy serves. The service itself binds loopback only by default;
  a non-loopback private bind is an explicit deployment choice, and public
  exposure is rejected unless the audited override flag is set.
- The public-bind override, if used, is an explicit flag, fails closed by default, and
  emits a high-severity audit event (draft; ADR 0012 §5). No request is authenticated
  or authorized from forwarding or identity headers (ADR 0012 §4).
- Firm settings that weaken sign-in (the `passkey_required_for_new_device` setting in
  either direction, passkey removal) are administrator actions recorded in the audit log.
- CSRF, on every non-GET browser route: exact `Origin` match against `allowed_origins`
  (missing `Origin` is a rejection), a per-session CSRF token carried in a custom header
  browsers do not send cross-site, and the session cookie itself. Cookies are `Secure`,
  `HttpOnly`, `SameSite=Strict` — the sign-in site has no cross-site need, so Strict is
  the conservative choice. Login start and code verification use the draft's short-lived
  pre-auth transaction — a random identifier bound to browser state — carrying its
  own short-lived pre-auth CSRF token and checked with the same exact-`Origin`
  same-origin rule, instead of a session cookie.

### D5 — WebAuthn crate: licence evidence

- **Candidate:** `webauthn-rs` (kanidm) with `webauthn-rs-proto`/`webauthn-rs-core`.
- **Licence evidence:** the published `standards/licences.md` (storytold/craft-contrib)
  has an explicit MPL-2.0 section that **allows `MPL-2.0` for third-party dependencies
  used unmodified** (verified by fetch, 2026-12-13). crates.io registry metadata
  retrieved 2026-12-13 shows every stable release from `0.1.0` through `0.6.3`
  (published 2026-12-10) reporting **MPL-2.0**, including `webauthn-rs-core 0.6.3`,
  `webauthn-rs-proto 0.6.3` and `base64urlsafedata 0.6.3`. The earlier blocker is
  resolved. No custom WebAuthn crypto is contemplated: verification uses the crate.
- **Obligations retained before adding the crate** (licences.md MPL-2.0 section and
  AGENTS.md rule 26):
  1. Qualify every transitive dependency's licence expression against the licences.md
     allowlist (MPL-2.0 is permitted per the section above; any other identifier not
     on the allowlist still needs an RFC before use), and review the crate's enabled
     feature set, trimming features whose dependencies are not qualified.
  2. Use the crate unmodified: no copying, vendoring, patching or `[patch]` entry
     without maintainer approval on the PR; a patched MPL-2.0 file's source MUST be
     published under MPL-2.0.
  3. Record the licence and notice (licences.md: `ATTRIBUTION.md` and `NOTICE`), and a
     package that ships MPL-2.0 code must tell users where to get its source and keep
     its licence and notice files.
  4. The adding PR names the crate and the services that ship it, and pins the exact
     version with recorded provenance. No `cargo deny` configuration exists in this
     workspace today, so the transitive licence check is manual.

### D6 — New-device passkey policy, administrator recovery, notification

Matches ADR 0012 §1 without weakening anything, using a conservative browser-only
device notion that does not depend on the deferred desktop token slice:

- **New device (browser pilot):** every new authenticated browser session is treated
  as a new device. Existing authenticated sessions continue until their normal expiry
  or revocation. There is no remembered-device bypass.
- **Firm setting** `passkey_required_for_new_device` (default **off**). When off, an
  emailed code may sign in a new browser session exactly as ADR 0012 §1 allows.
- When **on**, a user who has ever registered a passkey must use a passkey or
  fresh email proof plus a valid administrator recovery authorization to create
  a session. Users who have never registered a passkey may still use email.
  Passkey sign-in is an alternative to email, not a second mandatory step.
- **Requirement persistence:** record whether the user has ever registered a
  passkey, regardless of the setting at registration. Removing the last passkey
  does not clear this marker. Turning the firm setting on applies it to existing
  passkey users too.
- **Administrator recovery:** an authorized admin grants the user a single-use,
  15-minute recovery authorization and records a high-severity audit event. Using it
  requires fresh email proof in the same sign-in transaction; the authorization is
  consumed atomically on successful new-session creation and does not permanently
  clear the policy. It is also the recovery path when an RP-ID rename invalidates
  passkeys while the setting is on (ADR 0012 §Consequences), and the
  granting administrator must be active. Before enabling strict policy, require
  a second active administrator with independently usable recovery access. A
  hostname migration must preserve an authenticated admin session until recovery
  grants are issued; do not promise unattended recovery from total admin lockout.
- **New-device notification:** every successful sign-in that creates a new browser
  session — emailed code or passkey, regardless of the setting — queues a notice
  in the same transaction as session creation. A worker sends it through D7 and
  retries failure without resending a login code or rolling back the session.
  The notice names the time (and a device label once #186 adds one), never
  authenticating content. Delivery failures are audited without sensitive data;
  user-facing success does not claim a notice was delivered until it was.
- Policy-specific failure messages (passkey or recovery authorization required) are
  returned only after the emailed code has proven inbox control; before that, responses
  stay generic and identical for unknown and disabled users.

### D7 — Email transport for the pilot

- The pilot transport is an operator-controlled, local sendmail-compatible
  executable: the service runs it directly (argv, no shell) and hands the
  message to its standard input. It is configured by executable path under
  `email_delivery` and runs with the service's own privileges; no provider
  credentials exist in the pilot.
- Tests never perform a live send: tests use a fake in-process sink that records
  deliveries, and the executable path is exercised against a stub fixture.
- Production delivery (provider SMTP or API) is unqualified in this pilot;
  replacing the transport is a separately qualified later change.
- Update (#375): `email_delivery` may now also select SMTP submission
  (`linchpin-sendmail` `SmtpTransport`): implicit TLS or required STARTTLS with
  verified certificates, plain only to loopback, password from a file read at
  start-up, and the configured `from` as envelope sender. The sendmail form is
  unchanged and stays the recommended Auth setting (the Linchpin relay,
  #377); firm SMTP is meant for Sign and Share mail. A provider API transport
  is still not implemented.

## Risks and gaps

- Linux dependency qualification below is a snapshot, not permission to ship a
  different feature/target/version graph. Recheck the actual lockfile in #185.
- Email delivery: the pilot transport is the local sendmail-compatible executable
  (D7); no provider transport is implemented and production delivery remains
  unqualified (draft scope).
- Browser/runtime WebAuthn qualification is unresolved until an executable exists;
  unit tests stay deterministic.
- Single-replica limiter (D1) is an accepted pilot limitation, per the draft's scope.
- Markdownlint is unavailable; whitespace and relative-link checks substitute
  for this documentation-only phase. Runtime checks belong to later issues.


## Concrete state and interface contract

`services/auth` owns the schema and transaction methods; handlers never expose
raw database connections. Use opaque random IDs, foreign keys and bound SQL
parameters. UTC epoch seconds come from an injectable clock. The service is
single-instance; SQLite write transactions serialize competing mutations.

| Record | Required state / invariant | Owner issue |
| --- | --- | --- |
| firm | Singleton checked primary key, strict-new-device setting | #182 |
| user | Random ID, unique normalized email, display name, active/admin flags, ever-registered-passkey flag | #182/#184/#185 |
| session | SHA-256 of 32-byte random bearer, user FK, independent CSRF token binding, created/last-used/absolute expiry, revoked state | #183 |
| login transaction | Random browser-bound ID, CSRF binding, user FK or dummy state, HMAC, expiry, total attempts, resend count/timestamp, consumed state | #183 |
| limiter | HMAC-normalized address and peer/subnet keys, persisted rolling-window counters; same treatment for unknown users | #183 |
| passkey | Globally unique credential ID, user FK, RP ID, library credential state, created/revoked state | #185 |
| ceremony | Random ID, browser/session binding, user FK, kind, RP/origin, library state, five-minute expiry, consumed state | #185 |
| recovery grant | User FK, granting admin, 15-minute expiry, consumed/revoked state; at most one live grant per user | #185 |
| notice | User FK, event ID, timestamp, pending/delivered status and bounded retry time; no credentials | #183 |
| audit | Event ID, actor/subject internal IDs, UTC timestamp, fixed event/outcome; never email/name/code/token | #182 |

Public operations: `bootstrap`, `start_login`, `resend_code`, `verify_code`,
`authorize_session`, `sign_out`, `create_user`, `set_user_active`,
`start_registration`, `finish_registration`, `start_passkey_login`,
`finish_passkey_login`, `remove_passkey`, `grant_recovery`. Names describe the
contract, not mandatory Rust signatures. All return typed outcomes; HTTP maps
unauthenticated failures to generic responses. Admin mutations reauthorize the
actor inside the same write transaction as the mutation. Passkey finish consumes
ceremony state, updates credential state, rechecks current membership and
creates the session/notice/audit atomically. Removal racing authentication must
serialize against that credential check. Last-admin counting and disablement
share one write transaction. Device/family tables and interfaces wait for #186.

Normalize pilot email addresses by ASCII lowercase and trim; reject controls,
whitespace inside addresses, multiple `@`, missing local/domain components and
length over 254 bytes. This explicitly excludes internationalized addresses
until separately supported. Validate display names as bounded plain text and
escape all HTML output. Sendmail uses a fixed argv with recipients from validated
stored addresses, never shell interpolation; bound execution time to 10 seconds
and do not log message stdin or subprocess stderr.

Pre-auth state expires after 30 minutes, uses a separate host-only Secure,
HttpOnly, SameSite=Strict cookie and random 32-byte CSRF value. Authenticated
cookies use `__Host-` names, Path=/ and no Domain. No mutation on GET/HEAD.
Session authorization checks active membership/revocation on every request;
privileged writes repeat it inside their transaction. Consume valid email proof
even when strict policy prevents session creation; it must not become a reusable
credential. A recovery grant must predate the fresh login transaction.

## Configuration validation contract

Configuration is a deployment-owned JSON file, not mutable browser input.
Unknown fields fail startup. `server_address` is a canonical HTTPS origin with
no userinfo/path/query/fragment; `rp_id` is a DNS name equal to its host or a
label-boundary parent, never an IP or public suffix. `allowed_origins` contains
only that exact origin for this pilot. `tls` is explicitly `reverse_proxy`.
The operator verifies the browser-trusted certificate and private routing;
startup validation alone cannot prove network isolation.

`bind_address` is a literal IP and port, default 127.0.0.1. Reject unspecified,
multicast, link-local and public binds without the explicit audited emergency
flag; permit explicit RFC1918, IPv6 ULA and 100.64.0.0/10 private-network binds.
Non-loopback transport requires operator network protection. Ignore forwarding
headers for both authorization and limiter attribution: rate limits use socket
peer IP, so proxied clients share its 10/hour budget. Record this conservative
pilot limit rather than trusting spoofable client-IP headers.

`data_directory` and `email_delivery.executable` are absolute operator-owned
paths. Reject unsafe writable state paths/symlinks, use owner-only directory/file
permissions and refuse serving before bootstrap. Configuration contains no
email-provider credentials. The public-bind override is CLI-only, defaults off,
and must be audited before binding. Bootstrap uses local operator-controlled
input only and never HTTP. Restrict access to process arguments; do not retain
bootstrap personal details in shell history or logs.

## Dependency qualification evidence

Candidate is pinned `webauthn-rs =0.6.3`, defaults disabled, feature
`danger-allow-state-serialisation` only, to persist short-lived ceremony state
server-side. Never expose serialized ceremony state to browsers; expire and
consume it once. No attestation trust-chain feature is needed for ordinary
user-verified passkeys. Do not enable user-presence-only security-key mode.

Sources:

- <https://raw.githubusercontent.com/storytold/craft-contrib/main/standards/licences.md>
- <https://crates.io/api/v1/crates/webauthn-rs/0.6.3>
- <https://crates.io/api/v1/crates/webauthn-rs-core/0.6.3/dependencies>

An isolated Cargo metadata resolution (Rust floor 1.95, outside this repository)
and `cargo tree --target x86_64-unknown-linux-gnu -e normal,build` produced **152
runtime/build packages**. Their licence expressions contain only MIT,
Apache-2.0, Unicode-3.0, MPL-2.0, Unlicense, BSD-2-Clause and BSD-3-Clause, all
permitted by the standard (including its explicit MPL exception). Legacy
`MIT/Apache-2.0` metadata means alternative licensing. No OpenSSL, GPL/LGPL or
unlisted identifier appears in this Linux runtime/build graph.

The complete cross-target metadata has 216 dependencies, including `fiat-crypto
0.3.0` (BSD-1-Clause alternative) and `r-efi 7.2.0` (LGPL alternative). Neither
is in the qualified Linux runtime/build graph. Because repository policy checks
every identifier, no other target or graph containing these is approved here.
No prohibited source was read. #185 must repeat qualification against its actual
locked graph, preserve source/notice obligations and stop on any new identifier.
No dependency or production code is added by #181.

## Scope disposition and phase acceptance

Owner authorized conservative security choices; D1–D7 record that disposition.
Accepted ADR #168 supersedes the old draft. Optional strict new-device policy,
admin recovery and notices are retained; browser sessions conservatively count
as new devices. Desktop revocation/exchange tests in #184 belong to #186;
#185 recovery includes strict-policy enforcement, not email bypass. These are
explicit scope corrections to the original issue text, not runtime completion.

Native Admin already uses the shared Unified shell on the reviewed integration
base. Future Auth integration extends `apps/admin`, reusing
`crates/linchpin-workspace` and `crates/linchpin-theme`; Sign is reference only,
not an implementation dependency. Admin assembles Start navigation, center task
content and End details, and owns selection/collapse state. Shared shell controls
render placement, toggles and focus handling. Do not fork shell behavior.

Gate A membership administration (#184) remains service-owned browser behavior,
not native Admin wiring. Auth owns membership and revocation; Admin must call
its authorized operations, never open its database. The proposed availability
contract still needs per-product audience and permission decisions before any
protected read is wired. Browser cookies are not desktop service credentials;
network access, fixture success and a responding endpoint confer no authority.
Do not invent these cross-product contracts in #182–#185. Native integration,
Sign/Share adoption and desktop credentials remain separately scoped after Gate A.

Keep setup and backup evidence unverified until owning services provide proof.
Later Admin integration must discard evidence on logout, revoked permission,
failed refresh or changed firm and reject results from an obsolete request/context,
per `apps/admin/service-availability.md`. These are downstream integration gates,
not new browser-pilot acceptance requirements.

### Verification after baseline synchronization

- For #182's manifest work, add only Auth's service/workspace registration and
  scoped dependencies; inspect the diff for unrelated pin or member changes. Recheck
  the actual dependency graph rather than inheriting the isolated #181 licence
  snapshot as qualification of the updated workspace.
- Run each phase's Auth checks against the synchronized workspace. Native shell
  changes are not needed for Gate A. If separately scoped work changes the shell,
  follow its README: test and Clippy `linchpin-workspace`, `linchpin-admin` and
  `linchpin-sign`, plus Sign's WASM library check and native accessibility proof.
- Preserve existing scoped CI. Auth CI work needs its own reviewable change;
  do not alter workflows inside a feature/fix phase or claim existing product
  workflows test Auth automatically.
- Finish, personally review/fix, verify and commit #182 before #183, then #184,
  then #185. No native UI completion, protected availability read, real delivery
  or backup proof is implied by this baseline refresh.

#181 acceptance is the reviewed contract, Linux candidate licence qualification,
configuration/state/transaction specification and recorded security choices.
No service, production delivery, browser ceremony or restore test is claimed.
Subsequent issues must implement and prove their acceptance before local commit.
