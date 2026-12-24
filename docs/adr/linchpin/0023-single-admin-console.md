# ADR 0023: One Linchpin application and admin console

**Status:** Accepted 2026-12-19. Implementation is in progress. Each security
change (decisions 4 and 5) and the image-role rename (decision 8) still needs
operator approval before its implementation PR merges.

**Date:** 2026-12-19

Builds on [ADR 0013](0013-auth-service-admission.md),
[ADR 0014](0014-staff-browser-access.md),
[ADR 0015](0015-firm-container-stack.md) and
[ADR 0016](0016-annual-licensing.md). Amends [ADR 0004](0004-shared-ai-workflow-api.md)
for administration only. Supersedes the navigation and ownership sections of
`apps/admin/README.md`. See the [ADR index](INDEX.md) and the
[delivery plan](../../plans/single-admin-console.md).

**Amended (2026-12-24):** [ADR 0028](0028-browser-only-staff-app.md) replaces decision 7. Native Admin is removed before
full parity, and `crates/linchpin-workspace` is removed with it.

## Context

Firm administration is split across four surfaces:

| Surface | Path | State on `dev` |
|---|---|---|
| Native Admin (`linchpin-admin`) | `apps/admin` | 11 task destinations. Most show unavailable, synthetic or unverified states. Sign-in is qualified on Linux only. Not shipped in the Windows release or the firm image. |
| Browser application | `services/linchpin-web`, `/app/admin/*` | Real People, Share sender, plan and licence, firm name, Sign invitation and onboarding pages, behind `admin_gate`. |
| Auth admin routes | `services/auth`, `/admin*` | `/admin` redirects to `/app/admin/people`. The POST routes serve the browser application. |
| AI admin console | `ee/services/ai-workflows/adminui` | Separate Go console with its own passkeys, invitations, recovery, 16-administrator cap and dedicated hostname. No durable audit. Local test fixture, not deployed. |

PR #80 proposes a Rust AI assistant core under `ee/`, local-only by default,
in place of a cloud-default Go service.

Firm Setup stage 7 already sends the new administrator to
`/app/admin/onboarding` (`apps/firm-setup/src/prepare/staff_pilot.rs`).
ADR 0014 gives staff one PWA for Admin, Sign and Share. ADR 0016 routes plan
activation through the browser application and says native Admin does not fetch.
Native Admin duplicates its People, Share sender and plan work, and its People
task only opens the browser page.

The service has three names: `staff-web` (ADRs, release manifest schema 1),
`linchpin-web` (crate, image role, paths) and "Linchpin Web" (README).

The firm stack runs on the firm's own tailnet (ADR 0015 decision 2). Staff
reach the admin console over Tailscale only. No admin page needs a public
listener.

## Decision

1. **One application and console.** `/app` is the only Linchpin user
   interface. `/app/admin` is its only firm admin console.
   There is no native admin app. Auth remains the identity authority.
   Each product service still authorizes its own operations (ADR 0013).

2. **Information architecture.** `/app/admin` uses the task navigation
   that native Admin defined: People & access, Signing setup, Secure sharing,
   Email delivery, Activity & audit, System & backups, Plan & usage, and
   AI. Each section shows only the state that its owning service verifies.
   A section with no owning service says that it is unavailable. It does
   not show controls that do nothing (rule 15).

3. **Private network, named external dependencies.** The console needs only
   the firm tailnet. These features need outbound internet access. They are
   already decided in other ADRs:

   | Feature | Needs | Source |
   |---|---|---|
   | Tailscale connection and key renewal | Tailscale coordination | ADR 0015 decision 2 |
   | Trusted HTTPS certificate for the staff hostname | Certificate renewal | ADR 0012 |
   | Emailed sign-in codes, Sign mail | Linchpin API mail relay | ADR 0015 decision 5 |
   | Send for signature, Sign plan state | Linchpin API | ADR 0015 decision 4 |
   | Plan activation and receipt fetch | Licensing authority | ADR 0016 |
   | Cloud AI provider (not the default) | The approved provider | Separate decision with owner approval |

   AI uses a local, firm-hosted provider by default (PR #80, AI assistant
   port spec). AI administration and local AI runs need only the tailnet.

   When one of these dependencies is not reachable, the affected section
   shows "Unavailable: needs a connection to <dependency>". All other sections
   continue to work. Passkey sign-in does not need the mail relay.

4. **AI administration is a section of the console.** The Linchpin
   application serves
   `/app/admin/ai` (activity, providers, models) behind `admin_gate`. Auth
   registers a `linchpin:ai:management` audience. Its operations are in the
   [staff operation contract](../../../linchpin/contracts/firm-apps/staff-operations.md).
   The application exchanges the administrator's session for a delegated
   token. It
   calls the AI policy owner. The AI policy owner checks each request with
   Auth admission before it acts, as Share does.

   - The AI policy owner keeps ownership of model policy, application
     grants, provider connections, provider credentials and its admission
     gate (ADR 0004). PR #80 M0 and M1 decide what it is and how it
     deploys: a Rust AI core under `ee/`. This ADR does not add a release
     image role for it.
   - The application renders pages and forwards requests. It does not
     store, log or
     cache a provider credential. A provider credential goes from the
     browser form or the provider callback to the AI policy owner only.
   - The provider callback URL is on the staff origin. The browser follows it
     over the tailnet. The provider never calls the firm stack.

5. **Retire the Go AI console.** Do not change the separate identity in
   `ee/services/ai-workflows/adminui` step by step. Delete `adminui`
   (passkey sign-in, invitations, `/setup`, `/join`, `/recover`, the
   `-recover` operator mode, the administrator cap and the dedicated
   hostname) when the Rust AI core serves decision 4. Until then, it stays a
   local test fixture and is not deployed. Auth's administrator recovery
   covers lockout. Activity & audit says that no durable admin audit exists
   until an audit store is decided.

6. **One setup path.** Firm Setup owns installation (stages 1 to 7). Its
   last stage opens `/app/admin/onboarding`. That page is the only setup
   checklist. Each item links to its section and shows verified state from
   the owning service, or "not verified".

7. **Retire native Admin.** Delete `apps/admin` after the application
   covers every
   capability in the [parity table](../../plans/single-admin-console.md#parity).
   Do the deletion in its own PR and list every removed test (rule 32).
   `crates/linchpin-workspace` stays, because Sign and Share use it.

8. **No Web product.** "Web" is a delivery mechanism, not a product or
   bounded context. The user-facing product is Linchpin:
   - Prose: "Linchpin" or "browser application" when the delivery
     mechanism matters. Retire `staff-web`, `linchpin-web`, "Linchpin Web"
     and standalone "Web" as names.
   - Directories: `services/app` and `deploy/app`.
   - Cargo package and binary: `linchpin-app`.
   - Release image role: `app`, renamed in place in manifest schemas 2
     and 3. Manifests that name `linchpin-web` stop verifying. The only
     signed release that does so is the synthetic pilot
     `v0.1.0-windows-synthetic-rc1`. It is not a production release.
   - Manifest schema 1 role `staff-web`: delete it with `ROLES_V1`. Setup
     already rejects schema 1 (`MIN_SCHEMA = 3`).
   - Auth audience: `linchpin:app:session`, renamed in place from
     `linchpin:web:session`. Existing pilot service credentials are replaced;
     the old audience is not accepted alongside the new one.
   Accepted ADRs keep their original wording. This ADR records the mapping.

## Alternatives

- **Keep native Admin as a second console.** Rejected. It needs Windows
  sign-in, a release channel and a second client for every service
  operation. No requirement needs native administration on the tailnet.
- **Keep the separate AI console.** Rejected. It puts a second identity
  store, a second recovery path and a second hostname inside one firm stack.
  ADRs 0012 and 0013 make Auth the identity authority.
- **Port AI policy into the application.** Rejected. It duplicates the AI
  policy owner's admission gate and lock order. The application renders.
  The AI policy owner owns policy.
- **Package the Go AI service as a release image now.** Rejected. PR #80
  replaces it with a Rust AI core. A new image role would ship code that
  is to be deleted.
- **Add manifest schema 4 for the `app` role.** Rejected. It keeps two
  role names in Setup to protect only a synthetic pilot release.

## Consequences

- One sign-in, one origin and one navigation for administrators.
- The native admin code, its Linux-only sign-in path and its synthetic
  fixtures go away. The Share verification fixture and AI reads must move
  first.
- Auth gets a new audience and new operations. This is a security change.
- Activity & audit stays honest: no durable audit store yet.
- The rename touches many files and conflicts with open branches that
  edit `services/linchpin-web`. Do the directory move as a move-only PR.
  Do the package, binary and image-role rename in a separate PR.
- The image-role rename changes a signed release contract. The synthetic
  pilot RC1 no longer verifies in new Setup builds. The next pilot release
  must be signed with role `app`.
- AI administration waits for PR #80 M1.

## Verification

- Application integration tests: every `/app/admin/*` route refuses a staff
  (non-admin) session and a missing session. Every AI route refuses a
  request that Auth does not admit, before the AI policy owner acts.
- With the outbound route blocked, the console loads and each section
  listed in decision 3 shows its named unavailable state.
- No provider credential appears in application logs, responses or state files.
- After decision 5, no AI component has a listener that accepts a sign-in.
- Setup verifies a manifest with role `app` and rejects one with role
  `linchpin-web`.
