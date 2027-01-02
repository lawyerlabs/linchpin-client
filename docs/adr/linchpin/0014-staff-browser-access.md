# ADR 0014: Staff browser access through one private origin

**Status:** Accepted by the operator on 2026-12-14. Auth, Sign and Share
owner review applies to each implementing change.

**Rename (2026-12-16):** the `staff-web` service in this ADR is now `linchpin-web`, and its session audience is `linchpin:web:session`. No behaviour changed.

**Issues:** Epic #273 (internal),
#274 (internal) (front door),
#275 (internal) (browser
sign-in). Builds on [ADR 0012](0012-staff-sign-in-and-private-network.md)
and [ADR 0013](0013-auth-service-admission.md). Departs from Craft rule 11
(Rust-only apps) for browser code; see Decision 5.

**Current reading:** The context below records the original baseline. [ADR 0015](0015-firm-container-stack.md) refines the network topology and moves the Sign staff check to staff-web in firm mode. For current operation policy, see the [staff operation contract](../../../linchpin/contracts/firm-apps/staff-operations.md) and [ADR index](INDEX.md).

**Draft amendment (lawyerlabs/linchpin-ops#80):** Accepted by the operator on 2026-12-22. See [ADR 0026](0026-draft-app-plugin.md) decision 9 for the editor page exception to decision 5, and decision 10 for the browser storage rule.

**Amended (2026-12-24):** [ADR 0028](0028-browser-only-staff-app.md) removes the desktop apps, so the consequence
"Desktop apps keep their native flows" no longer applies.

## Context

Epic #273 asks for one installable PWA in which staff sign in once and
use Admin, Sign and Share. The approved product decisions are: one private
HTTPS origin per firm over Tailscale, one same-origin protected session
cookie, no credentials in browser storage, URLs or offline caches, and
online-first operation. Evidence below is from `linchpin-apps-dev` at
`e71f2d244`.

- Auth already has a browser session: `__Host-auth-session`, `Secure`,
  `HttpOnly`, `SameSite=Strict`, `Path=/`, 12-hour absolute and 30-minute
  sliding idle lifetime (`services/auth/src/router.rs:37-41`,
  `store/challenge.rs:43-44`). Mutations need the exact Origin and a
  session-derived CSRF token.
- Products do not accept that session. Management routes accept an
  audience-bound delegated token and check it through
  `/internal/v1/admission/check` (ADR 0013). Only native clients can get a
  delegated token (`POST /native/delegate`).

  **Note (2026-12-26):** [ADR 0028](0028-browser-only-staff-app.md) removed this path.

- Auth admission policy v1 admits only active firm administrators
  (`services/auth/src/store/admission.rs:434`).
- Signing authenticates every caller with one shared
  `SIGNING_CALLER_TOKEN` on `127.0.0.1:8092`, with no per-user
  authorization in the hosted signing adapter. ADR 0012 §8 blocks real-user
  Send until this changes.
- Share sender routes (`/api/v1/shares*`) use Share-issued sender device
  credentials, not Auth. Auth registers `share.sender.*` operations, but no
  Share route calls them.
- Share serves staff sender routes and public recipient routes
  (`/s/{id}`, `/v1/shares/*`, `/assets/*`) on one listener. Only Share has
  proxy configuration (`deploy/share/`).
- Auth supports one firm per installation (`firm.id = 'firm'`) with a
  stable installation ID (`lpa_…`).

## Decision

1. **One private staff origin per firm.** `tailscale serve --bg` is the
   front door. It terminates HTTPS with the tailnet certificate for the
   firm's `<name>.<tailnet>.ts.net` hostname, answers only on that name,
   and accepts only tailnet peers. Path mounts (`--set-path`) form an
   explicit allowlist, each forwarding to a loopback service:
   - Auth browser and native paths.

     **Note (2026-12-26):** The native paths are removed ([ADR 0028](0028-browser-only-staff-app.md)).

   - The staff web service (Decision 3) under `/app/`, including the web
     manifest and service worker.

   Nothing is mounted at `/` unless it is a deliberate route, so unmounted
   paths return 404. Product service listeners, `/internal/*`, `/manage/*`
   and the Signing adapter stay on loopback with no mount. Public recipient
   routes are never served on the staff origin; they stay on the separate
   public recipient site described in ADR 0012 §7. Services ignore the
   `Tailscale-User-*` headers that `tailscale serve` adds (ADR 0012 §4).
   Add a separate reverse proxy only for a need `tailscale serve` cannot
   meet, and record that need.

   Open for #274: Auth currently serves its pages at `/`, `/login` and
   `/passkeys`. Either move Auth under a path prefix such as `/auth/`, with
   every link and redirect updated, or let `staff-web` own `/`. #274
   decides, with Auth owner review.

2. **Auth's existing session is the only browser credential.** The PWA
   reuses `__Host-auth-session` unchanged. No product sets its own browser
   cookie. Initial lifetimes stay at 30 minutes idle and 12 hours absolute
   until the Auth owner changes them. Sign-out is Auth's `POST /sign-out`.
   It ends the session, so all three workspaces lose access on their next
   request.

3. **A staff web service holds all product credentials on the server.**
   A new Rust service, `staff-web`, renders the PWA pages and performs
   product calls for the browser. For each protected request it:
   1. Sends the session cookie value to a new Auth endpoint, called with
      `staff-web`'s service credential. Auth validates the session and
      returns a short-lived delegated token for the named product audience.
      The token is bound to that session, so it dies when the session is
      signed out or revoked.
   2. Calls the product with that token. The product checks it through the
      unchanged ADR 0013 admission path.

   Delegated tokens never reach the browser. `staff-web` does not cache
   allows and does not keep tokens beyond one request. A denied or failed
   session check returns a locked state, and the open workspace locks.
   Products keep enforcing permissions on every operation, including
   direct calls that bypass `staff-web`.

4. **Firm binding.** One deployment serves one firm. `staff-web` is
   configured with the expected hostname and Auth installation ID, and it
   fails closed at startup and on each Auth answer if they differ. Auth
   answers already carry the firm and installation, as checked in
   `crates/auth-client/src/admission.rs:191-192`.

5. **Browser UI technology.** `staff-web` renders accessible HTML on the
   server from Rust, the same pattern as the Auth pages. Handwritten
   browser JavaScript is limited to:
   - the service worker, which caches only versioned static shell assets
     and never caches pages, API responses or anything carrying identity;
   - the update prompt, which offers a new version when active work is
     safe, or applies it at next launch;
   - unsaved-work warnings and same-origin form submission helpers.
   [ADR 0018](0018-staff-workspace-browser-enhancement.md) adds a narrow
   exception for workspace navigation, local Share preview, same-tab
   Share retention and one pinned editor script.

   This departs from Craft rule 11 (Rust only, no handwritten JavaScript).
   Reason: a PWA requires a service worker and a manifest, and #280
   requires a human screen-reader pass. Native HTML gives the browser's
   accessibility tree directly. egui compiled to WASM draws on a canvas
   and depends on a parallel accessibility layer. The JavaScript stays
   small, has no framework or build step, and is served under the same
   strict CSP as Auth.

6. **Product readiness is a prerequisite, not part of the shell.**
   - Admin (#277) can start once Decisions 1–3 exist, because the plan
     routes in Share and Signing already use delegated admission.
   - Sign (#278) needs Signing to replace the shared caller token with ADR
     0013 admission for draft, package, send and status before a browser
     can call it.
   - Share (#279) needs sender operations to accept Auth delegated identity
     (`share.sender.*`), coordinated with #257.
   - The initial rollout used administrator-only policy v1. The staff
     operation contract records policy v2 for eligible active members.
     Plan activation still requires firm administrator authorization.

## Considered options

- **A. Server-side staff web service with an Auth session bridge
  (chosen).** Credentials stay on the server. Products keep one admission
  path. Cost: a new service and one new Auth endpoint, plus one extra
  internal call per protected request.
- **B. Products accept the Auth session cookie.** Each product would
  validate the cookie with Auth. This puts session and CSRF handling in
  three services, exposes product listeners to the browser, and departs
  from ADR 0013. Rejected.
- **C. Browser holds delegated tokens in memory.** The browser would call
  a delegation endpoint and then call products directly. Tokens become
  readable by any script on the origin, and products need browser-facing
  CORS and CSRF handling. Rejected by the "no credentials in browser"
  decision.
- **D. egui apps compiled to WASM.** This would reuse the native app code
  and stay Rust-only, but it puts the screen-reader gate at risk and still
  needs a service worker. Rejected for the first release.
- **E. Rust DOM framework compiled to WASM.** Accessible and Rust-only,
  but it adds a framework, a licence review and a WASM build chain for
  pages that the server can render directly. Not selected; reconsider if
  client-side interaction grows beyond small helpers.

## Consequences

- Auth needs one new private endpoint (session to delegated token) and a
  service credential for `staff-web`. This is #275's Auth change and needs
  Auth owner review.
- A new `staff-web` service, `tailscale serve` mount configuration and
  setup and recovery documentation are needed (#274, #276). Live tailnet
  qualification of the mounts happens after implementation.
- Auth is a runtime dependency of every browser operation. An Auth outage
  shows the disconnected state; it never falls back to cached authority.
- Revocation takes effect on the next protected request. An idle
  workspace locks when its recheck fails.
- (Retired: [ADR 0028](0028-browser-only-staff-app.md).) Desktop apps keep their native flows. The PWA does not replace them for
  workflows outside the first browser release.
- Signing and Share prerequisite changes belong to their owners and need
  their own issues.

## Amendment 1 (2026-12-15): Share encryption runs in the browser (#279)

**Status:** Accepted by the operator on 2026-12-15 for #279. Share owner
review applies to the implementing PR.

Share is end-to-end encrypted. The base key goes only into the link
fragment (share-v1 §1.8), and the service sees only ciphertext. Decision 3
would put plaintext and keys on `staff-web` if it encrypted on the server.

- The Share workspace loads one Rust WebAssembly module, built from
  `services/staff-web/share-module` with `wasm-bindgen`. It uses
  `crates/share-workflow` for encryption, review and the link, as the
  recipient viewer does. Plaintext, keys and passwords stay in the page.
- The module sends only ciphertext and share-v1 request bodies to
  same-origin `staff-web` routes under `/app/share/api/`. `staff-web`
  exchanges the session for a `linchpin:share:staff` delegated token and
  forwards the request to Share's private staff listener. Decision 3 is
  unchanged: the token never reaches the browser.
- The page CSP adds `'wasm-unsafe-eval'` to `script-src`. This allows
  compiling the same-origin module and nothing else.
- This extends Decision 5. The module is generated from Rust; the only
  new handwritten JavaScript is the two-line loader.
- Retry runs inside the open page and reuses the same share ID and
  idempotency key, so a retry never creates a second share. A refresh
  drops the key, so the person starts again. The service sweeps the
  abandoned uncommitted share.
