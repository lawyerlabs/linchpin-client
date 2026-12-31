# Plan: one Linchpin application and admin console

**Note (2026-12-26):** The parity table and ticket T7 are older than [ADR 0028](../adr/linchpin/0028-browser-only-staff-app.md).
`apps/admin` and `crates/linchpin-workspace` are removed. Do not keep or restore them.
The mail page exists (`/app/admin/email`).

Delivers [ADR 0023](../adr/linchpin/0023-single-admin-console.md). Each
ticket is one PR from `origin/dev` to `dev`. Do not start a ticket before its
dependencies merge.

## Parity

Native Admin capability and where it goes. [ADR 0028](../adr/linchpin/0028-browser-only-staff-app.md)
removed `apps/admin` on 2026-12-24, before every row had an application home. The
open rows showed synthetic or unavailable states in native Admin, so no working
task was lost. They stay open here.

| Native Admin capability | Browser application today | Ticket |
|---|---|---|
| People: open Auth staff management | `/app/admin/people` (full member, device, passkey, link management) | none, already covered |
| Secure sharing: sender list, enable/disable, enrolment code, devices, revoke | `/app/admin/people/{id}/share/*` | T2 (section page that links in) |
| Secure sharing: synthetic Share check | none | T2 (keep as test fixture or drop, decide in T2) |
| Plan & usage: read, receipt activation | `/app/admin`, `/app/admin/{product}/activate`, licence routes | none, already covered |
| Signing setup: Add signing walkthrough (synthetic) | Sign invitation and destination on `/app/admin` | T2 (real state replaces the synthetic walkthrough) |
| System & backups: service availability (fixture only) | TLS and destination state in `PageState` | T2 |
| Email delivery | none in either | T2 (unavailable state) |
| Activity & audit | none in either | T2 (unavailable state, no durable audit) |
| AI activity, providers, models, model test | Local configuration only at `/app/admin/ai` | T4 |
| Set up your firm checklist | `/app/admin/onboarding` (two links) | T6 |

## Tickets

### T0: Rename directories to `app` (move only)

- **Depends on:** nothing. Do it first, because later tickets edit the same
  files.
- **Scope:** `git mv services/linchpin-web services/app` and
  `deploy/linchpin-web deploy/app`. Update path references in
  `Cargo.toml` members, `.github/workflows/apps.yml` paths,
  `.github/scripts/select-app-checks.py` and its test, `deploy/firm/Dockerfile`,
  `deploy/firm-stack/*`, `scripts/*`, README files and current docs. Replace
  product-name references in current docs and comments.
- **Do not change:** package, binary, image role or audience (T0b does
  those), accepted ADR text, `docs/progress/*`.
- **Note:** the CI selector and workflow edits are a CI change (rule 17). Put
  them in a separate PR that lands with T0, or get the maintainer's approval
  to combine them.
- **Check:** full Rust checks from `AGENTS.md`.

### T0b: Rename package, binary, image role and audience

- **Depends on:** T0. **Signed release contract change:** operator
  approval before merge (approved in principle 2026-12-19: rename in place).
- **Scope:** Cargo package and binary `linchpin-web` → `linchpin-app`.
  `IMAGE_ROLES` in `apps/firm-setup/src/release.rs`: `linchpin-web` → `app`.
  Auth audience `linchpin:web:session` → `linchpin:app:session`; replace
  pilot service credentials and do not accept both audiences.
  Delete `ROLES_V1` and the schema 1 branch; update the release tests and
  `linchpin/contracts/firm-apps/fixtures/release-v1-envelope.json` users.
  `deploy/firm/Dockerfile` target and paths, `deploy/firm-stack/*`
  service names and `FIRM_IMAGE_LINCHPIN_WEB`, `deploy/firm/init`,
  `deploy/firm/rehearsal/*`, `deploy/firm/readiness/*`, release and
  publish scripts. CI edits in their own PR (rule 17).
- **Do not change:** accepted ADR text, `docs/progress/*`.
- **Check:** full Rust checks; `deploy/` Python and Go tests. A release
  test verifies a manifest with role `app` and rejects role
  `linchpin-web`. `grep -rn "linchpin-web\|staff-web"` outside the excluded
  files returns nothing.
- **Effect:** synthetic pilot RC1 no longer verifies in new Setup builds.
  The next pilot release is signed with role `app` and issued credentials
  for audience `linchpin:app:session`.

### T1: Accept ADR 0023

- **Depends on:** owner approval.
- **Scope:** set the status, update `INDEX.md`, replace the navigation and
  ownership sections of `apps/admin/README.md` with a pointer to the ADR.
- **Check:** docs only.

### T2: Admin sections in the Linchpin application

- **Depends on:** T0, T1.
- **Scope:** `services/app`. Add the left navigation from ADR 0023
  decision 2. Add pages for Signing, Sharing, Email, Audit and System. They
  reuse existing data (`PageState`, `share_management`, plan) and link to
  People. Email and Audit show unavailable states. Add the named
  "needs a connection to X" states from decision 3.
- **Decide in the PR:** keep the synthetic Share check as an application
  integration test, or drop it.
- **Check:** application integration tests for each route: admin allowed,
  staff denied, missing session denied. Keyboard and accessibility-tree check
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

### T4: AI section in the Linchpin application

- **Depends on:** T2, T3, and PR #80 M1 (Rust AI core). **Security
  change:** operator approval before merge.
- **Scope:** Rust AI core: accept Auth-admitted delegated tokens for
  activity, provider and model reads and writes, all behind its admission
  gate. Application: `/app/admin/ai` pages, a client to the AI core, provider
  callback on the staff origin. Deployment shape (in-process or its own
  image) comes from PR #80, not this plan. Default provider is local.
- **Rules:** the application never logs, stores or caches a provider
  credential. The AI core keeps the ADR 0004 lock order: gate before policy and provider
  state.
- **Check:** AI core tests and application integration tests. Denied
  admission reaches no AI operation. No credential in application logs or responses. With
  the outbound route blocked, local AI administration still works and a
  cloud provider shows the named unavailable state.

### T5: Retire the Go AI console

- **Depends on:** T4 merged. **Security change:** operator approval
  before merge.
- **Scope:** delete `ee/services/ai-workflows/adminui`. Delete or retire
  the rest of `ee/services/ai-workflows` as PR #80 decides. Do not change
  the Go identity code step by step before this.
- **Check:** no AI component has a route that starts a sign-in. List every
  removed test in the PR (rule 32).

### T6: One onboarding checklist

- **Depends on:** T2.
- **Scope:** `/app/admin/onboarding` lists every section with its verified
  state or "not verified". Firm Setup stage 7 text matches. Remove the
  "Set up your firm" checklist claim from the native Admin README.
- **Check:** application test: no item shows verified without its service's
  confirmation.

### T7: Retire native Admin

**Done by ADR 0028**, without waiting for the dependencies below.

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
T0 ─┬─ T0b
    ├─ T2 ─┬─ T6 ──────────┐
T1 ─┤      └─ T4 ─ T5      ├─ T7
    └─ T3 ──┘              │
PR #80 M1 ── T4 ───────────┘
T8 (any time)
```
