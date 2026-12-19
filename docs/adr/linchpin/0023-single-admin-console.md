# ADR 0023: One firm admin console in Web

**Status:** Proposed. Not implemented. Needs owner approval. Decisions 4 and 5
change authentication and authorization for AI administration and need
separate operator approval before merge.

**Date:** 2026-12-19

Builds on [ADR 0013](0013-auth-service-admission.md),
[ADR 0014](0014-staff-browser-access.md),
[ADR 0015](0015-firm-container-stack.md) and
[ADR 0016](0016-annual-licensing.md). Amends [ADR 0004](0004-shared-ai-workflow-api.md)
for administration only. Supersedes the navigation and ownership sections of
`apps/admin/README.md`. See the [ADR index](INDEX.md) and the
[delivery plan](../../plans/single-admin-console.md).

## Context

Firm administration is split across four surfaces:

| Surface | Path | State on `dev` |
|---|---|---|
| Native Admin (`linchpin-admin`) | `apps/admin` | 11 task destinations. Most show unavailable, synthetic or unverified states. Sign-in is qualified on Linux only. Not shipped in the Windows release or the firm image. |
| Web admin | `services/linchpin-web`, `/app/admin/*` | Real People, Share sender, plan and licence, firm name, Sign invitation and onboarding pages, behind `admin_gate`. |
| Auth admin routes | `services/auth`, `/admin*` | `/admin` redirects to `/app/admin/people`. The POST routes serve Web. |
| AI admin console | `ee/services/ai-workflows/adminui` | Separate Go console with its own passkeys, invitations, recovery, 16-administrator cap and dedicated hostname. No durable audit. |

Firm Setup stage 7 already sends the new administrator to
`/app/admin/onboarding` (`apps/firm-setup/src/prepare/staff_pilot.rs`).
ADR 0014 gives staff one PWA for Admin, Sign and Share. ADR 0016 routes plan
activation through Web and says native Admin does not fetch. Native Admin
duplicates Web's People, Share sender and plan work, and its People task only
opens the Web page.

The service has three names: `staff-web` (ADRs, release manifest schema 1),
`linchpin-web` (crate, image role, paths) and "Linchpin Web" (README).

The firm stack runs on the firm's own tailnet (ADR 0015 decision 2). Staff
reach the admin console over Tailscale only. No admin page needs a public
listener.

## Decision

1. **One console.** `/app/admin` in Web is the only firm admin console.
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
   | AI provider connection, model test, workflow runs | The approved provider | ADR 0004, ADR 0006 |

   When one of these dependencies is not reachable, the affected section
   shows "Unavailable: needs a connection to <dependency>". All other sections
   continue to work. Passkey sign-in does not need the mail relay.

4. **AI administration is a section of the console.** Web serves
   `/app/admin/ai` (activity, providers, models) behind `admin_gate`. Auth
   registers a `linchpin:ai:management` audience. Its operations are in the
   [staff operation contract](../../../linchpin/contracts/firm-apps/staff-operations.md).
   Web exchanges the administrator's session for a delegated token. It
   calls the AI service on the stack's internal network. The AI service
   checks each request with Auth admission before it acts, as Share does.

   - The AI service keeps ownership of model policy, application grants,
     provider connections, provider credentials and its admission gate
     (ADR 0004).
   - Web renders pages and forwards requests. It does not store, log or
     cache a provider credential. A provider credential goes from the
     browser form or the provider callback to the AI service only.
   - The provider callback URL is on the staff origin. The browser follows it
     over the tailnet. The provider never calls the firm stack.

5. **Remove the separate AI identity.** After decision 4 works, the AI
   service removes its passkey sign-in, invitations, `/setup`, `/join`,
   `/recover`, the `-recover` operator mode, the administrator cap and the
   dedicated-hostname requirement. Auth's administrator recovery covers
   lockout. Activity & audit says that no durable admin audit exists until
   an audit store is decided.

6. **One setup path.** Firm Setup owns installation (stages 1 to 7). Its
   last stage opens `/app/admin/onboarding`. That page is the only setup
   checklist. Each item links to its section and shows verified state from
   the owning service, or "not verified".

7. **Retire native Admin.** Delete `apps/admin` after Web covers every
   capability in the [parity table](../../plans/single-admin-console.md#parity).
   Do the deletion in its own PR and list every removed test (rule 32).
   `crates/linchpin-workspace` stays, because Sign and Share use it.

8. **One name: Web.** The service is "Web" in prose. Its directory is
   `services/web` and its deploy reference is `deploy/web`. Retire
   `staff-web` and "Linchpin Web" as names in current documents.
   These identifiers stay unchanged, because changing them breaks signed
   or deployed contracts:
   - Cargo package and binary `linchpin-web`. This matches
     `linchpin-auth-server` and `linchpin-share-server`.
   - Release image role `linchpin-web`, and role `staff-web` in manifest
     schema 1. Accepted releases must still verify.
   - Auth audience `linchpin:web:session`.
   Accepted ADRs keep their original wording. This ADR records the mapping.

## Alternatives

- **Keep native Admin as a second console.** Rejected. It needs Windows
  sign-in, a release channel and a second client for every service
  operation. No requirement needs native administration on the tailnet.
- **Keep the separate AI console.** Rejected. It puts a second identity
  store, a second recovery path and a second hostname inside one firm stack.
  ADRs 0012 and 0013 make Auth the identity authority.
- **Port AI policy into Web.** Rejected. It duplicates the AI service's
  admission gate and lock order. Web renders. The AI service owns policy.
- **Rename the package and image role to `web`.** Rejected for now. A role
  rename needs a new release manifest schema and gains nothing for users.

## Consequences

- One sign-in, one origin and one navigation for administrators.
- The native admin code, its Linux-only sign-in path and its synthetic
  fixtures go away. The Share verification fixture and AI reads must move
  first.
- Auth gets a new audience and new operations. This is a security change.
- Activity & audit stays honest: no durable audit store yet.
- The rename touches many files and conflicts with open branches that
  edit `services/linchpin-web`. Do it as a separate move-only PR.

## Verification

- Web integration tests: every `/app/admin/*` route refuses a staff
  (non-admin) session and a missing session. Every AI route refuses a
  request that Auth does not admit, before the AI service acts.
- With the outbound route blocked, the console loads and each section
  listed in decision 3 shows its named unavailable state.
- No provider credential appears in Web logs, responses or state files.
- After decision 5, the AI service has no listener that accepts a sign-in.
