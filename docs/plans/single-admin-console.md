# Plan: one firm admin console in Web

Delivers [ADR 0023](../adr/linchpin/0023-single-admin-console.md). Each
ticket is one PR from `origin/dev` to `dev`. Do not start a ticket before its
dependencies merge.

## Parity

Native Admin capability and where it goes. Delete `apps/admin` (T7) only
when every row has a Web home.

| Native Admin capability | Web today | Ticket |
|---|---|---|
| People: open Auth staff management | `/app/admin/people` (full member, device, passkey, link management) | none, already covered |
| Secure sharing: sender list, enable/disable, enrolment code, devices, revoke | `/app/admin/people/{id}/share/*` | T2 (section page that links in) |
| Secure sharing: synthetic Share check | none | T2 (keep as test fixture or drop, decide in T2) |
| Plan & usage: read, receipt activation | `/app/admin`, `/app/admin/{product}/activate`, licence routes | none, already covered |
| Signing setup: Add signing walkthrough (synthetic) | Sign invitation and destination on `/app/admin` | T2 (real state replaces the synthetic walkthrough) |
| System & backups: service availability (fixture only) | TLS and destination state in `PageState` | T2 |
| Email delivery | none in either | T2 (unavailable state) |
| Activity & audit | none in either | T2 (unavailable state, no durable audit) |
| AI activity, providers, models, model test | none | T4 |
| Set up your firm checklist | `/app/admin/onboarding` (two links) | T6 |

## Tickets

### T0: Rename to Web (move only)

- **Depends on:** nothing. Do it first, because later tickets edit the same
  files.
- **Scope:** `git mv services/linchpin-web services/web` and
  `deploy/linchpin-web deploy/web`. Update path references in
  `Cargo.toml` members, `.github/workflows/apps.yml` paths,
  `.github/scripts/select-app-checks.py` and its test, `deploy/firm/Dockerfile`,
  `deploy/firm-stack/*`, `scripts/*`, README files and current docs. Replace
  `staff-web` and "Linchpin Web" with "Web" in current docs and comments.
- **Do not change:** package or binary `linchpin-web`, image role
  `linchpin-web`, `ROLES_V1` `staff-web`, audience `linchpin:web:session`,
  accepted ADR text, `docs/progress/*`.
- **Note:** the CI selector and workflow edits are a CI change (rule 17). Put
  them in a separate PR that lands with T0, or get the maintainer's approval
  to combine them.
- **Check:** full Rust checks from `AGENTS.md`. `grep -rn "staff-web"`
  outside the excluded files returns nothing.

### T1: Accept ADR 0023

- **Depends on:** owner approval.
- **Scope:** set the status, update `INDEX.md`, replace the navigation and
  ownership sections of `apps/admin/README.md` with a pointer to the ADR.
- **Check:** docs only.

### T2: Admin sections in Web

- **Depends on:** T0, T1.
- **Scope:** `services/web`. Add the left navigation from ADR 0023
  decision 2. Add pages for Signing, Sharing, Email, Audit and System. They
  reuse existing data (`PageState`, `share_management`, plan) and link to
  People. Email and Audit show unavailable states. Add the named
  "needs a connection to X" states from decision 3.
- **Decide in the PR:** keep the synthetic Share check as a Web integration
  test, or drop it.
- **Check:** Web integration tests for each route: admin allowed, staff
  denied, missing session denied. Keyboard and accessibility-tree check
  (rule 21). All user text in English through the translation system.

### T3: Auth audience for AI management

- **Depends on:** T1. **Security change:** operator approval before merge.
- **Scope:** `services/auth/src/store/admission.rs`: add
  `linchpin:ai:management` with `ai.activity.read`, `ai.provider.read`,
  `ai.provider.connect`, `ai.provider.disconnect`, `ai.model.read`,
  `ai.model.update`, `ai.model.test`. Admin only. Add the rows to
  `linchpin/contracts/firm-apps/staff-operations.md`.
- **Check:** Auth admission tests: administrator admitted, staff denied,
  unknown operation denied.

### T4: AI section in Web

- **Depends on:** T2, T3. **Security change:** operator approval before merge.
- **Scope:** AI service: accept Auth-admitted delegated tokens on its
  existing `/v1/admin/ai/*` reads, and add the provider and model write
  routes, all behind the same gate. Web: `/app/admin/ai` pages, a loopback
  or internal-network client, provider callback on the staff origin.
- **Rules:** Web never logs, stores or caches a provider credential. Lock
  order in the AI service stays gate, then console, then provider store.
- **Check:** Go tests (`go test -race ./...`) and Web integration tests.
  Denied admission reaches no AI operation. No credential in Web logs or
  responses. Blocked outbound route gives the named unavailable state.

### T5: Remove the separate AI identity

- **Depends on:** T4 deployed and verified in a rehearsal. **Security
  change:** operator approval before merge.
- **Scope:** `ee/services/ai-workflows/adminui`: delete passkey sign-in,
  invitations, setup, join, recover, `-recover`, the administrator cap,
  the dedicated-host flag and their pages and tests. Update its README.
- **Check:** Go tests. The AI service has no route that starts a sign-in.
  List every removed test in the PR (rule 32).

### T6: One onboarding checklist

- **Depends on:** T2.
- **Scope:** `/app/admin/onboarding` lists every section with its verified
  state or "not verified". Firm Setup stage 7 text matches. Remove the
  "Set up your firm" checklist claim from the native Admin README.
- **Check:** Web test: no item shows verified without its service's
  confirmation.

### T7: Retire native Admin

- **Depends on:** T2, T4, T6 merged. The parity table has no open row.
  **Irreversible:** operator approval before merge.
- **Scope:** delete `apps/admin`. Remove it from workspace members, the
  CI selector (separate CI PR, rule 17), the README components table and
  `select-app-checks.py`. Keep `crates/linchpin-workspace`.
- **Check:** full Rust checks. List every removed test (rule 32).

### T8: Move the Auth README

- **Depends on:** nothing.
- **Scope:** move `apps/auth/README.md` to `services/auth/README.md`. Fix
  links. `apps/` then holds only apps.
- **Check:** link check of changed files.

## Order

```
T0 ─┬─ T2 ─┬─ T6 ──────────┐
T1 ─┤      └─ T4 ─ T5      ├─ T7
    └─ T3 ──┘              │
T8 (any time)   T4 ────────┘
```
