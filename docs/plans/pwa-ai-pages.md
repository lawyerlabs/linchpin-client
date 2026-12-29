# Plan: AI administration in the Linchpin PWA

Status: **Draft for operator review.** Written 2026-12-24. Checked against `dev`
at `a58aec8` on 2026-12-29. Design only. It approves no code, provider,
credential, image or client data.

Delivers the AI rows of [ADR 0023](../adr/linchpin/0023-single-admin-console.md)
and refines T4 and T5 of the [admin console plan](single-admin-console.md).
Each ticket is one PR to `dev`.

The browser application is the only staff app
([ADR 0028](../adr/linchpin/0028-browser-only-staff-app.md)). `apps/admin` is
deleted, so no Linchpin interface shows AI administration today. Native code is
cited at commit `3799ac0`, because the paths are no longer on `dev`.

## Summary

- Native Admin never managed AI for a real firm. Its three pages were readers.
  They showed live data only in tests.
- The Go AI service is not deployed. ADR 0023 decision 5 retires its console.
- Auth already has the AI permissions. Nothing uses them yet.
- `services/app` can already call one model on a loopback address. Linchpin does
  not include a model runtime, so a standard installation has no model to show.
- So build in two phases. **Phase A** adds one AI page and a real test of the
  local model. It needs no new service. **Phase B** adds provider keys, model
  policy and an activity record. It starts only if the operator approves a
  cloud provider (decision 1).

### Changed on 2026-12-29

- Ticket A0 is done: the native Admin app and its CI probe are removed.
- The PRs that A1 waited for (#267 to #269 and #272 to #274) are merged.
- Phase A has one page, not three. `DESIGN.md` now says: "Do not show a page that
  has no content yet." Providers and Activity have no content before phase B.
- AI is in the **Tools** group of Settings. The old rail list is gone.
- A2 no longer changes Auth. Only a browser session can get an AI token now.
- Decision 7 is new: when to build phase A.

## 1. What native Admin did

This is history. It shows what phase B must cover. Sources:
[`ai_activity.rs`][n-act] (client and wire types), [`ui.rs`][n-ui]
(pages), [`tests/it/main.rs`][n-test], [`ai_activity_probe.rs`][n-probe].

| | AI activity | AI providers | AI models |
|---|---|---|---|
| Opened from | Activity & audit | System & backups | System & backups |
| Code in `ui.rs` | `ai_activity` (798), `ai_records` (1062) | `ai_providers` (896) | `ai_models` (936), `model_records` (971) |
| Request | `GET /v1/admin/ai/activity` | `GET /v1/admin/ai/providers` | `GET /v1/admin/ai/models` |
| Shows | Provider connected, rotated or disconnected, with UTC time. Synthetic rewrite results, with provider and time. | Names of saved providers: OpenAI, OpenRouter | Approved models (label, model, catalog ID). For each app: granted models, the rewrite assignment, and if its connection is available. |
| Actions | Load, Retry | Load | Load, Retry, "Simulate model test" |
| Cannot do | See who acted, prompts, cost or real runs | Add, replace, test or remove a key | Approve, grant or assign a model |

**The model test** was part of the models page, not a separate page. It sent
`model_id` to `POST /v1/admin/ai/model-tests`. The client refused any host that
was not a literal loopback IP. The button showed only when the host supplied a
test and both the reader and the loaded data were synthetic. The results were:
completion, access only, failed, target unavailable, and stale result.

**States.** Each page separated: not connected, ready, loading, loaded, empty,
sign-in required, denied, unavailable, not reachable, and response not verified.
A notice marked synthetic data.

**Permissions.** The client sent one bearer credential for each request. The
service decided. The normal launch supplied no reader, so the pages stayed
unavailable even after sign-in.

**Safeguards to keep:**

- HTTPS origin only, no proxy, no redirect, 10-second limit, 512 KiB limit.
- Unknown fields, providers and actions are refused. At most 1024 records of
  each kind are accepted.
- Credentials and response text are never logged.
- A session change clears the data and drops late results.
- Status changes are announced. Focus returns to the action.

The native tests and the CI probe went with the app.

## 2. What exists, and what is missing

### 2.1 The Go AI service (`ee/services/ai-workflows`)

Its README calls it a local test fixture. That is correct for deployment, but
some parts are real code.

| Part | State |
|---|---|
| Root program `main.go` | Fixture. Listens on `127.0.0.1:8789` with one test token, firm and caller. Returns a fixed answer. An opt-in flag calls a gateway with synthetic text. |
| `adminui/internal/providerconn` | Real storage code. Encrypted file, exclusive lock, connect, rotate, disconnect, and 1024 audit events. Holds OpenAI and OpenRouter keys. Linux only. |
| `internal/modelpolicy` | Real policy logic, in memory only. A restart clears it. |
| `adminui` console and `ai-admin` | Real HTTPS console, with its own passkeys, invitations and recovery. This is a second identity system. |
| Shared reads: activity, providers | Real handlers over the real store. No program mounts them. Only tests do. |
| Shared read: models | Works only in the synthetic runtime. It always returns `synthetic: true`. |
| Shared model test | Synthetic runtime, loopback HTTPS and a stub only. |
| `workflow/completion.go` | A tested handler. No program mounts it. |
| Live OpenRouter test | One request, armed by an operator flag. Its release gates are open. |

**Authentication.** The shared handlers need a bearer token and an authority
supplied by the host: `AIReadAuthority` or `SyntheticModelTestAuthority`. The
repository has only test versions. Nothing connects them to Auth.

**Writes.** There is no shared write API. Provider and model changes exist only
as HTML forms behind the console's own passkey session.

**Deployment.** No image role, Compose file or Setup step names this service.

### 2.2 The PWA and Auth

| Item | Verified state on `dev` |
|---|---|
| AI pages | None. No Settings page names an AI provider or model. |
| Settings | `ADMIN_PLACES` in `router.rs` has three groups: Firm, Tools and Plan. The open rail and app-wide Search read it. `settings_items` and `settings_directory` make the Settings page, with a status for each row. |
| Page parts | `router/ui.rs` and `router/icons.rs` have the shared buttons, messages, tables and states. The catalogue tests refuse a class that is not in the catalogue and a look that the owner did not approve. |
| Admin check | `admin_gate` in `router.rs`. Missing session 401, staff 403, Auth down 503. |
| Auth permissions | T3 is done. `linchpin:ai:management` has `ai.activity.read`, `ai.provider.read`, `ai.provider.connect`, `ai.provider.disconnect`, `ai.model.read`, `ai.model.update` and `ai.model.test`. Administrators only. See the [staff operation contract](../../linchpin/contracts/firm-apps/staff-operations.md). |
| Auth tokens | Auth issues a delegated token only from a live browser session. One session can have 32 live AI tokens. Auth refuses the next one until a token expires, after 5 minutes at most. |
| Auth client | No AI admission client. `PluginAdmission` in `crates/auth-client/src/admission.rs` is the nearest pattern. All clients share one check of the reply, `Decision::answers`. |
| Local model | `assistant.loopback` in `config.rs` sets one address and one model. `assistant.rs` calls it through `OpenAiClient`, off the server threads, with a 60-second read limit. The address must be a literal loopback IP. No credential is used. |
| Entitlement | A real assistant run needs a verified `chat` module grant. If not, it makes no model call. |
| Assistant sources | Built-in synthetic sources only. No firm document reaches a model. There is no chat screen. |
| Service pattern | The Manage plugins pages: session exchange, loopback HTTP, bounded reply, key form with no read-back, one-use confirmation, audit export. |
| Rust AI core | `ee/crates/assistant` answers questions from sources. It has no provider store, model policy, admission or activity record. |

### 2.3 Gaps

| Area | Gap |
|---|---|
| API | No deployed AI management service. No write contract. |
| Authentication | No service checks the AI permissions with Auth. No setup step creates a credential for the AI audience. |
| Provider keys | The PWA has no safe owner for an AI key. Only the Go store has one. |
| Tenancy | One stack serves one firm. Auth's firm key is always `firm`, so a service must also check the Auth and product installation IDs. The Go shared handlers do not do this themselves. |
| Audit | Auth records that a session got a delegated token. It does not record the audience or the AI operation. The Go store records an actor, but the read API omits it. Real assistant runs leave no record. |
| Policy | Current AI intent is [local model only, no cloud](../intent/chat-surface.md). ADR 0023 leaves a cloud provider to a separate decision. **No approved use for an OpenAI or OpenRouter key exists today.** |
| Label | The assistant preflight always says `glimmer-multi (firm server)`, even if another model is configured. Fix this in its own PR. |

**Not verified:** a running deployment, a real local model in the firm stack, and
any provider. It was not checked that a firm can get a `chat` grant. Compose
services share a network namespace, so a model must also join it to be on
loopback. No Compose file has a model service, and the development setup writes
no `assistant` block.

### 2.4 The CI check

Commit `944149e` removed the native app and its probe from `ai-workflows.yml`.
The job now runs only the Go format check and the two Go modules with `-race`.
No test now joins a Rust client to the Go handlers. That is acceptable, because
no program mounts those handlers.

**Replacement:**

1. **Phase A:** PWA integration tests in `services/app/tests/it`. The existing
   Rust apps workflow runs them.
2. **Phase B:** one test that drives the PWA routes against the real Rust AI
   service in the same process. `plugin_full_run.rs` is the pattern. No example
   binary is needed.

## 3. Recommended design

### 3.1 Place and routes

Add one **AI** entry to the **Tools** group of Settings, after Manage plugins.
Add it to `ADMIN_PLACES`, so that the rail and Search show it, and to
`settings_items` and `settings_directory`, so that the Settings page shows it. Its status is "Local model configured", "Test mode" or
"Not configured".

Phase A has one page. In phase B, that page links to Providers and Activity,
because they then have content.

| Route | Page | Phase |
|---|---|---|
| `GET /app/admin/ai` | AI: the local model | A |
| `POST /app/admin/ai/test` | Test the model | A |
| `GET /app/admin/ai/providers` | Providers | B |
| `GET /app/admin/ai/activity` | Activity | B |
| `POST /app/admin/ai/providers/{provider}/key` | Save or replace a key | B |
| `POST /app/admin/ai/providers/{provider}/disconnect[/confirm]` | Disconnect | B |
| `POST /app/admin/ai/models/{action}` | Approve, revoke, grant, assign | B |

Settings pages have no left or right panel ([panel placement](../../DESIGN.md#panel-placement)).
Do not add an Assistant tab or a placeholder. On a phone, the page is in the
Settings list.

Use the shared parts for each button, message, table and state. Phase A needs no
new style rule, so it needs no new approved look.

### 3.2 Access

- Only a firm administrator can open an AI page. Every route calls `admin_gate`
  first. A staff member gets the existing "Administrators only" page.
- Each `POST` needs the exact `Origin`, a body limit and a strict form.
- An operation that calls a model or the AI service also needs an Auth
  admission for its own `ai.*` operation. `admin_gate` alone is not enough.
- A model test uses all three Auth phases: `admission`, `effect` just before the
  call, and `disclosure` before the result is shown. All phases must return the
  same person. If the session ends during the test, the page shows no result.

### 3.3 Path from the browser

```text
Phase A   browser → services/app → local model (loopback)
                        └→ Auth: ai.model.test

Phase B   browser → services/app → AI service (loopback) → approved provider
                                       └→ Auth: ai.* for every operation
```

The browser sends only a form to the staff origin. It never gets a delegated
token, an address, a connection reference or a key.

In phase B the AI service is the only owner of keys, model policy and the
activity record. It is a Rust service in `ee/services/ai`, as ADR 0023 decides.
It uses the patterns of `ee/services/plugins`. The application forwards one
request at a time and stores nothing.

**Provider keys (phase B):**

- The administrator types a key in a password field with `autocomplete="off"`.
- The application holds it in `Secret` for one request only. It does not log it,
  and it does not put it in an error, a URL or a page.
- The service encrypts the key. No route returns it, or any part of it.
- The page shows "Saved", the provider and the time. To change a key, the
  administrator types a new one.
- Disconnect needs a one-use confirmation. The page says that Linchpin does not
  revoke the key at the provider.
- Saving needs the current data-sharing notice, as the Go store requires.
- A saved key is not a tested key, an approved model or permission to run.

Browser authorization for OpenRouter is not in the first release. A typed key
covers the need without a callback route.

### 3.4 What each page says

Pages are server-rendered. A `GET` reads the current state, so there is no
"Load" button. The pages work without JavaScript.

**Phase A: the AI page**

| State | Text |
|---|---|
| Not configured | "No AI model is configured on this server." |
| Synthetic mode | "Test mode. Answers are samples. No model is used." No test button. |
| Configured | The model name, "Address on this server", and "Not tested on this page". Test button. |
| No `chat` module | "Your plan does not include the Assistant." No test button. |
| Plan cannot be read | "Linchpin cannot check your plan now. Try again later." No test button. |

In each state, the page also says: "Linchpin does not connect to cloud AI
providers. It does not keep a record of AI activity." This text replaces the two
empty pages.

**Phase B**

| Page | State | Text |
|---|---|---|
| Providers | Service down | "The AI service cannot be reached. Nothing was changed." |
| Activity | No records | "No AI activity is recorded." |

- Never show a failed or missing read as an empty list.
- "Configured" is not "working". Only a completed test can say that the model
  answered, with its time. The result is not stored, so the next page load does
  not repeat the claim.
- A loopback address does not prove that data stays in the firm. The page must
  not claim that.
- Do not show the model's address. Identifiers are only on **System**, under
  "Technical details".
- Show synthetic service data with a visible notice. In a production
  configuration, refuse it.

### 3.5 The model test in phase A

- It sends the fixed text "Reply with the word ready." There is no text box. No
  document, name or firm data is sent.
- It uses the configured model only. There is no choice of model and no
  fallback. An extra form field is refused.
- It applies the assistant's rules: `chat` grant first, then the fail-closed
  guard, then one call.
- One test runs at a time. A second request gets "A test is already running."
- It runs off the async threads, as assistant runs do, and has a time limit.
- Results are: the model answered, not reachable, no answer in time, answer not
  valid, answer too large, and test not allowed. The page does not show the
  model's text. It says that the test does not measure answer quality.
- It changes no setting.

### 3.6 Accessibility

- One `h1` for each page, and tables with header cells. Times are readable and
  name their time zone.
- Results use `role="status"`. Refusals use `role="alert"`. No state uses colour
  alone.
- The test button's name includes the model name.
- All actions work by keyboard, at 390 px width and at 200% zoom.
- After a `POST`, the page has the result in a message below the header. While a
  test runs, the browser shows its normal page load. No new script is needed.
- Use the existing `data-guard` form protection for the key form.

## 4. Pull requests

**S** marks a security-sensitive PR. It needs operator review before merge.
Rust checks are the ones in `AGENTS.md`, for the changed crates. Every PR adds a
progress fragment.

### Phase A

**A0. Remove the native probe from CI. Done** in `944149e` on 2026-12-24.

**A1. Add the AI page, read-only.**
- Files: new `services/app/src/router/ai.rs`; `router.rs` (route,
  `ADMIN_PLACES`, `settings_items`, `settings_directory`); a small read accessor
  in `assistant.rs`; new `services/app/tests/it/ai.rs`; the parity row in
  `single-admin-console.md`.
- Depends on: decision 7. No open PR blocks it.
- Accept: the page calls no model and no provider. Text matches section 3.4. The
  catalogue tests pass with no change to `approved-look.txt`.
- Tests: administrator allowed; staff, missing session and Auth outage refused;
  each configuration state; model name escaped; no address, path or credential in
  the HTML; exactly one current rail link; Search finds AI for an administrator
  and not for staff.

**A2. Add the AI admission client. S**
- Files: `crates/auth-client/src/admission.rs` and its tests.
- Depends on: nothing. Can run in parallel with A1. Merge it with or just before
  A3, so that no unused client stays on `dev`.
- Accept: the client uses the shared reply check, as `PluginAdmission` does. The
  target type is `ai_installation`. A slow or malformed answer is a refusal. Auth
  does not change.
- Tests: allow, deny, wrong installation, wrong audience, timeout. Auth's own
  tests already refuse staff and unknown operations.

**A3. Add the model test. S**
- Files: `router/ai.rs`, `assistant.rs`, `config.rs`, `main.rs`, `tests/it/ai.rs`,
  `deploy/app/README.md` (AI credential and installation ID), and the
  development setup in `deploy/compose/dev-setup.py`.
- Depends on: A1, A2, and decision 2. A2 can be in the same PR.
- Accept: section 3.5. If the AI credential is not configured, the page says so
  and has no test button. If Auth refuses one more token, the page says to try
  again in 5 minutes.
- Tests, with a loopback fake model: exactly one call with the fixed text; zero
  calls for staff, a wrong origin, a denied admission, a missing `chat` grant, an
  unreadable plan and an extra field; no result after a session ends during the
  test; a second test is refused; each failure has its own text; the fake
  model's reply text never appears in the page or a log.
- Manual check: keyboard and a screen reader. Say in the PR what was not tested.

### Phase B: only after decision 1

**B1. Decide and write the contract.** Docs only.
- Files: an ADR amendment (cloud use, data allowed, retention, activity record)
  and `linchpin/contracts/firm-apps/ai-management-v1.md`.
- Accept: each route has its operation, phases, target, limits, error codes and
  example with synthetic data. Reads start from the Go shapes. Provider rows add
  a saved time and a "notice needed" state. Activity rows add the actor.

**B2. Add the AI service with reads. S**
- Files: new `ee/services/ai`, the workspace manifest, and the CI selector in a
  separate PR (rule 17).
- Depends on: A2, B1.
- Accept: loopback listener only. Every route checks Auth. Encrypted, locked
  state in the pattern of `ee/services/plugins`. Damaged state fails closed.
- Tests: the intent of the Go tests for the store, disclosure, policy and shared
  reads, including restart, wrong installation and revoked session.

**B3. Add provider connect and disconnect to the service. S**
- Depends on: B2.
- Accept: the actor and the change are saved in one write. A change makes old
  bindings invalid. No route returns a key.
- Tests: a marker key is absent from replies, logs, errors and plain state files;
  a revoked session cannot save; a failed write reports no success.

**B4. Add the Providers and Activity pages. S**
- Files: `router/ai.rs`, new `services/app/src/ai.rs`, `config.rs`, `main.rs`,
  tests, and the full-run test from section 2.4.
- Depends on: B3.
- Tests: every phase B row of section 3.4; wrong origin; a used confirmation; an
  oversized reply; an unknown field; a lost reply says "unknown", not "failed";
  the marker key never returns to the browser.

**B5. Add model policy and move the model test. S**
- Depends on: B4 and a named second use of a model. One configured model needs
  no catalogue.
- Accept: approve, grant and assign stay separate. A test changes no permission.
  A result is dropped if the approval or the connection changed during the test.
  The service then owns the test, and the application's own test is removed.

**B6. Add the service to the firm stack. S**
- Files: a release schema with a new image role, Setup, credentials, backup and
  restore, and egress to the approved provider only.
- Depends on: B4. It needs its own ADR 0015 amendment. Do not change a
  distributed role list.
- Accept: a synthetic restore keeps connections and activity. With egress
  blocked, the pages load and name the unavailable provider.

### Cleanup

**C1. Retire the Go service. S**
- Files: delete `ee/services/ai-workflows` and, in a CI PR, its workflow. Update
  `AGENTS.md`, `README.md` and `NOTICE`.
- Depends on: A3 if decision 1 is "no cloud". If not, B5.
- Accept: list every removed test (rule 32). No AI component can start a
  sign-in.

### Order

```text
Decision 7 → A1 ─┐
A2 ──────────────┴→ A3 ─→ C1  (no cloud provider)
                     └──→ B1 → B2 → B3 → B4 → B5 → C1
                                         └→ B6
```

## 5. Operator decisions

| # | Decision | Recommendation |
|---|---|---|
| 1 | Can a firm connect a cloud AI provider? | **Not now.** Current intent is local only. Build phase A and stop. Start B1 when a named workflow and its data rules are approved. |
| 2 | Can `services/app` test its own local model before an AI service exists? | **Yes.** It already calls that model. ADR 0023 gives AI policy to a separate service, so record this as a narrow, temporary exception. The test changes no policy. |
| 3 | If phase B starts, which service owns keys and policy? | **A new Rust service,** as ADR 0023 decides. The Go code is faster to connect, but it needs an Auth client, a write API and durable policy, and it is Linux only. |
| 4 | When does the Go service go? | **After A3,** if decision 1 is "not now". Until then it stays a test fixture. It must not be deployed. ADR 0023 decision 5 waits for the Rust AI core, so an earlier removal needs a short amendment. |
| 5 | Must Linchpin keep a record of AI runs? | **Yes, before real client data.** Keep only the time, person, workflow, model, result and duration. Never keep text or file names. Decide the owner and the retention period. Phase A says that no record exists. |
| 6 | Does the model test need the paid `chat` module? | **Yes.** It keeps one rule: no grant, no model call. |
| 7 | When does phase A start? | **When Linchpin has a supported local model runtime.** Until then, each standard installation shows only "No AI model is configured on this server." The [AI surface page](../features/ai-surface.md) lists the choice of runtime as open. Start A1 earlier only if a pilot firm runs its own model. |

## 6. Risks and scope

| Risk | Control |
|---|---|
| An administrator reads "configured" as "safe" or "working". | Exact text in section 3.4. Only a test result can say that the model answered. |
| The model test becomes a way to send any text. | Fixed text, no text box, strict form, one test at a time. |
| A provider key leaks through a page, a log or a backup. | One owner, encryption, no read-back, marker-key tests. Phase B only. |
| An administrator loses access during a test. | A new Auth check before the result is shown. |
| Two services own AI policy. | The application owns none. B5 removes its test when the service has one. |
| A new container and image role add cost for little use. | Phase B needs an approved use first. |

**Out of scope:** the staff Assistant interface, questions about documents,
saved chat history, prompts, cost and token reports, choosing or downloading a
model, several models at the same time, automatic fallback, OpenRouter browser
authorization, key revocation at a provider, a general audit store, MCP or CLI
access, moving native or Go state, and any use of client data.

## Related work

On 2026-12-29, no other open PR in this repository adds these pages. Issues #155
to #158 are extraction work and do not overlap. #156 still names `apps/admin` and
needs a new home. #136 (merged) added the assistant endpoints that phase A
reuses.

[n-act]: https://github.com/lawyerlabs/linchpin-client/blob/3799ac02de07d315a086a49bd4c491ad10f1339d/apps/admin/src/ai_activity.rs
[n-ui]: https://github.com/lawyerlabs/linchpin-client/blob/3799ac02de07d315a086a49bd4c491ad10f1339d/apps/admin/src/ui.rs#L798-L1086
[n-test]: https://github.com/lawyerlabs/linchpin-client/blob/3799ac02de07d315a086a49bd4c491ad10f1339d/apps/admin/tests/it/main.rs#L211-L368
[n-probe]: https://github.com/lawyerlabs/linchpin-client/blob/3799ac02de07d315a086a49bd4c491ad10f1339d/apps/admin/examples/ai_activity_probe.rs
