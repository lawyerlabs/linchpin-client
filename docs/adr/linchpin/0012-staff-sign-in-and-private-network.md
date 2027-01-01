# ADR 0012: Staff sign-in by emailed code or passkey, over a private network

**Status:** Accepted (owner, 2026-12-13). Records owner decisions from the auth design discussion. See the [ADR index](INDEX.md) and [workspace README](../../../README.md) for current deployment decisions and implementation state.

**Date:** 2026-12-13

**Amended:** 2026-12-23 — [first administrator link](#amendment-first-administrator-link-2026-12-23)

**Amended:** 2026-12-24 — [sign-in limit for each device](#amendment-sign-in-limit-for-each-device-2026-12-24)

**Issues:** Parent #117 (internal). Records the design for #165 (internal), which blocks #119 (internal). Send allowance policy from #79 (internal).

[ADR 0014](0014-staff-browser-access.md) adds the shared browser session and PWA. [ADR 0015](0015-firm-container-stack.md) selects the firm-stack network, separate Share recipient hostname and hosted signing relay. [ADR 0016](0016-annual-licensing.md) governs the Free allowance and Paid terms.

**Amended (2026-12-24):** [ADR 0028](0028-browser-only-staff-app.md) retires decision 2 (desktop flow).

**Amended (2026-12-26):** [ADR 0023](0023-single-admin-console.md#amendment-one-mail-setting-for-each-firm-2026-12-26) adds mail settings in the browser.

**Amended (2026-12-31):** The number in decision 9 is superseded. Free Sign now
gives ten accepted Sign sends each UTC calendar month, in single-firm mode and in hosted firm mode.

## Context

A law firm runs Linchpin Sign and Share on its own server. The firm controls its users, credentials, keys and email delivery. [`services/auth/`](../../../services/auth/README.md) is the home for the shared authentication work. Before this ADR, that documentation listed the sign-in method, the desktop flow and the network exposure as open decisions.

These facts constrain the choice:

- A passkey belongs to one domain, its relying-party ID (RP ID). Passkeys need a stable hostname and HTTPS with a certificate that the browser trusts.
- Each firm runs its own server, so each firm has a different domain.
- The native macOS passkey API needs an Associated Domains entitlement that lists each domain at build time. A shipped binary cannot list every firm's domain.
- Linux has no platform passkey API.
- `AGENTS.md` rule 11 does not allow a webview in an app.
- An emailed code proves that a person can read that address. It does not prove firm membership or product permission.
- External recipients (Share-link recipients and Sign's external signers) are not firm staff. They cannot be required to join a firm's network. Their access flows belong to Share and Sign.

## Decision

1. **Sign-in methods.** Firm staff sign in with an emailed code or with a passkey.
   - The emailed code is the method for the first sign-in, a new device and recovery. The [amendment](#amendment-first-administrator-link-2026-12-23) makes one exception, for the first administrator.
   - A signed-in user may register a passkey. Later sign-ins may use it instead of an emailed code.
   - After either method succeeds, the server checks that the user exists in the firm and is active. Neither method alone grants access.
   - Both methods end in the same device credential and the same sessions. Nothing after sign-in depends on the method used.

   **Note (2026-12-26):** [ADR 0028](0028-browser-only-staff-app.md) removed the desktop
   sign-in. Sign-in now ends in a browser session.

   - An admin can remove a user's passkeys.
   - A firm setting can require that, after a user has a passkey, a new device signs in with a passkey or after an admin reset, not with an emailed code alone. Without it, a person with access to the mailbox gets past every passkey.
   - The user gets a "new device signed in" notice for each new device, whichever method was used.
2. **Desktop flow.** (Retired on 2026-12-24 by [ADR 0028](0028-browser-only-staff-app.md).) The desktop app opens the firm's sign-in page in the system browser. The browser runs the emailed-code or passkey step. The server returns a one-time code to a loopback address (`127.0.0.1:<port>`) on the device. The app exchanges that code for its device credential. A PKCE-style verifier binds the exchange to the app instance that started it. This is one flow, not a general OAuth or RFC 8628 server. The flow must also have:
   - a random `state` value, checked on return, to stop login injection;
   - a loopback one-time code that is single-use and expires in about 120 seconds;
   - a server that returns codes only to `127.0.0.1` or `[::1]`, on any port (RFC 8252 §7.3), and to no other address. Without this rule, an attacker who starts a sign-in with their own verifier can send the code to their own server and take over the account. PKCE alone does not stop that;
   - an app that rejects unrelated or invalid requests without consuming the flow, accepts one validated callback, then closes the listener, and gives up with a stated error after a timeout.
3. **Private network.** Firm staff reach the auth server and the internal APIs only through a private network. The network must give the server a stable hostname with a browser-trusted certificate.
   - Tailscale meets this with its `ts.net` name and `tailscale serve` or `tailscale cert`.
   - Other networks (Headscale, NetBird, ZeroTier, WireGuard) meet it when the firm points its own domain to the private address and gets a certificate through ACME DNS-01, or installs a private CA on every device.
   - The auth server does not depend on any one network product. It reads its hostname, RP ID, allowed origins and TLS setup from settings.
4. **Network membership is not authentication.** A device on the private network still signs in with an emailed code or a passkey. The server does not grant access from network identity headers, such as the ones `tailscale serve` adds. Private-network addresses may key rate limits and audit fields. They never authorize a request.
5. **Fail closed on exposure.** The server refuses to start if it would serve internal routes on a public address, unless an explicit override is set.
6. **Passkey RP ID.** The RP ID is the private-network domain. With Tailscale, use the tailnet name (for example `tail1234.ts.net`), not the machine name. Then a replaced or renamed server keeps its passkeys.
7. **External recipients.** For the current firm-stack topology, follow ADR 0015 decisions 3–4. The original route boundary is as follows. A public site serves only an allowlist of recipient routes and forwards them to the firm server over the private network. The product that owns each route checks the recipient's credential: Share for share links, Sign for signer links. The public site holds no signing keys, app keys, database or user data. The firm server does not trust identity or forwarding headers from it, and checks only the credential in the request.
8. **Interim, until this is implemented.** The prototype `SIGNING_CALLER_TOKEN` in the hosted signing adapter stays development-only on loopback. Send is not available to real users until staff sign-in is implemented and qualified.
9. **Send allowance.** Free Sign keeps the #79 (internal) policy: five accepted sends per deployment per UTC calendar month, shared across all callers. The sign-in method and the signed-in user do not change it. Paid terms are governed by ADR 0016.

## Alternatives considered

- **Emailed code only.** Rejected as the only method. It works, but each sign-in waits on email delivery. Passkeys give a faster and stronger repeat sign-in.
- **Native platform passkey APIs in the desktop app.** Rejected. macOS needs each domain at build time, Linux has no platform API, and only Windows works with any RP ID.
- **Embedded webview for the sign-in page.** Rejected by `AGENTS.md` rule 11.
- **General OAuth or OIDC server, or the RFC 8628 device grant.** Rejected for now. No third-party client or external identity provider needs them. The loopback flow covers the desktop app.
- **Network identity as the sign-in method.** Rejected. Network login proves membership of the network, not of the firm's user list. It would also tie authentication to one network product.
- **Auth and internal APIs on the public internet.** Rejected. The private network keeps the sign-in, admin and enrolment routes off the internet.
- **Require recipients to join the private network.** Rejected. Recipients are outside the firm.

## Consequences

- HTTPS is always present, so passkeys are always available. No "emailed code only, because no HTTPS" mode is needed.
- Every firm device must join the private network before sign-in works. The desktop client must show three separate errors: the server cannot be reached (check the private-network connection), sign-in was refused, and the account is disabled.

  **Note (2026-12-26):** [ADR 0028](0028-browser-only-staff-app.md) removed the desktop client.

- Renaming the private-network domain invalidates every passkey. Users then recover with an emailed code, unless the firm setting requires a passkey for new devices; under that setting, an admin must reset the user's new-device requirement before recovery. The admin documentation must warn about this before a rename.
- The certificate for the private hostname goes into public Certificate Transparency logs. Do not put the firm's name in the machine or network name.
- The sign-in page needs a small amount of JavaScript to call `navigator.credentials`. Rule 11 applies to apps; this page belongs to the server. Record this departure in the implementing PR.
- A phone passkey still works through the cross-device flow. The phone does not need to join the private network.
- Documenso signing links must point to the public recipient site, not to the private hostname.
- Deployment documentation needs one recipe for Tailscale and one for a firm-owned domain with ACME DNS-01. Product settings use generic names such as "server address" (`AGENTS.md` rule 22).
- Tests must show that the public site refuses internal routes, and that the server refuses an unsafe bind.

## Not decided here

- The implementation language and component boundaries for the auth server, email-code delivery and passkeys.
- The token format, API audiences, refresh, revocation timing and recovery details.
- How Share's existing senders, enrolment codes and device tokens migrate to the shared identity model.
- The server-side passkey library and the licence check against `standards/licences.md`.
- Whether one deployment always holds exactly one firm.

## Amendment: first administrator link (2026-12-23)

**Status:** Design approved by the owner, 2026-12-23. The code merge needs a separate owner approval. Tracked in linchpin-ops#106 (internal).

### Context

Decision 1 makes the first sign-in depend on working mail. If the mail setting is wrong, nobody can sign in, and nobody can correct it in the app.

### Decision

1. **One exception.** The first administrator may complete the first sign-in with a one-time link. All other staff keep decision 1.
2. **Local command only.** `auth-server bootstrap-link --config FILE` makes the link. It needs access to the Auth data directory. No network route can make a link.
3. **A short window.** The link works once and expires after 15 minutes. A new link cancels the earlier one. After any completed sign-in, no link works and the command refuses.
4. **Passkey required.** The link gives no session by itself. The passkey, the spent link, the session and the audit events are one transaction. A cancelled or failed passkey prompt does not spend the link.
5. **One person.** The link signs in only the administrator that setup created. It cannot create a user or change a role.
6. **Secret handling.** The token is random. Auth stores only a keyed hash of it. The token is in the URL fragment, so it does not go into server or proxy logs. The page removes it from the address bar and sends it only when the person selects the button.
7. **Request checks.** The requests need the exact Origin and a CSRF value. A wrong token counts against the sign-in rate limits. A correct token does not: behind a proxy all clients share one limit, and ordinary sign-in attempts must not block the only way in. Every refused link gives the same answer.
8. **Staff listener only.** The private Auth listener does not serve the page. A deployment without `staff_bind_address` cannot use the link.
9. **Mail can be off.** `"email_delivery": "disabled"` starts Auth without mail. It is explicit; a missing setting is still an error. Auth then sends no codes and no notices. Notices stay in the queue until mail works. The server log, the link page and the administrator's account page show a warning.
10. **Address not confirmed.** The link does not prove control of the administrator's address. The account page says so until the first emailed code succeeds.

### Consequences

- A person who can run commands as the Auth service user can sign in as the first administrator, but only before the first sign-in. That person can already read and change the Auth database.
- With mail off, new staff cannot sign in.
- If the sole administrator loses the passkey while mail is off, host recovery is available as described in `deploy/compose/README.md`; it revokes existing administrator sessions and passkeys and requires protected host access.
- The notice for a new sign-in still goes into the queue. The sign-in does not wait for it.

### Not included

Mail settings in the app, links for other staff, and sign-in from network identity (decision 4 above).

## Amendment: sign-in limit for each device (2026-12-24)

**Status:** Accepted by merge to `dev`. Built.

### Context

Auth allows 10 sign-in starts each hour for one client address. Tailscale Serve is the front door, so Auth sees one address, `127.0.0.1`, for all staff. The whole firm shares the 10 starts. On a pilot stack, the 11th start in an hour was refused. One person can also use up the limit and keep the other staff out.

### Decision

1. **An explicit setting.** `"staff_proxy": "tailscale_serve"` tells Auth that only Tailscale Serve connects to the staff listener. Without it, Auth ignores proxy headers, as before.
2. **The device address counts.** With the setting, the sign-in limits use the address in `X-Forwarded-For`. Serve replaces any value from the client with the tailnet address of the device.
3. **Safe for an unexpected header.** The header must be present once and hold one address. If not, Auth uses the socket address and the shared limit.
4. **Limits only.** The address does not identify a person and gives no access. Decision 4 above already permits private-network addresses to key rate limits. The numbers of the limits do not change.
5. **Guided setup turns it on.** The one-stack pilot always uses Tailscale Serve. A second `init` adds the setting to an earlier stack.

### Consequences

- A program on the server that can connect to the staff listener can choose the address, and so avoid the limit for one address. In the pilot stack, only the containers of the stack share that network. The limits for the subnet, the email address and wrong codes still apply.
- Other proxies must not use this setting. Many of them add to the header and keep the value from the client.
