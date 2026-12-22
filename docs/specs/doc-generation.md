# Document generation — tech spec

Status: provisional — pending owner approval; service not deployed.
Reconciled 2026-12-22 with the run-11 connector spec
(`orca/workspaces/linchpin-ops/auto-linchpin-tech-spec-planning-run-11-20261222T0200/docs/specs/2026-12-22-linchpin-legalx-connector-techspec-v1.md`):
this document is the single spec for issue #34. Generation-first is
retained; that spec's research-slice design is adopted as gated Slice 2
(§9), with its path/tool-name errors corrected against the checkout below.
Its §6.4 first-slice question is settled here, not reopened.

Date: 2026-12-22
Branch: `feat/documents`
Evidence base: `docs/progress/doc-generation-legalx-verification.md` (Task 1).
LegalX checkout inspected read-only: `~/sites/mcp-legalx` at `5e7cff9`.

This spec is written against the local `mcp-legalx` code contract only. The
deployed `app-legalx` DocGen service is **not deployed**
(`~/sites/mcp-legalx/src/config.py:253-255` — `HIDDEN_CAPABILITIES` includes
`docgen:draft` and `docgen:generate`, so all seven DocGen tools are filtered
from every `tools/list`). Nothing in this spec has been verified against a
live service. Re-verify the open questions in §8 against the deployed
service before Tasks 3–6 are treated as done.

## 1. First slice and non-goals

**First slice: generation only.** The first implementation covers the
generation path end-to-end: template selection (LegalX), facts submission,
draft status, assembly, submit-for-review, generation, and artifact-URL
retrieval. Research is a **later trait**, not part of this slice.

Decided facts (not to be re-litigated):

- **Templates: LegalX only in v1.** No local template authoring, no
  non-LegalX template source. `docgen_list_templates` is the only template
  catalogue.
- **Artifact: URL, never bytes.** The artifact is represented as
  `ArtifactUrl { url, expires_at }`. Linchpin never receives, stores, or
  forwards document bytes from the DocGen service; it fetches the artifact
  by URL only when the user opens it.
- **Guard inspects serialized facts JSON.** The guard check runs on the
  serialized `facts` JSON payload that is sent upstream, not on any
  pre-serialization in-memory representation.
- **Crate location: `ee/crates/docgen`.** The new crate lives at
  `ee/crates/docgen`; it does not go under the root `crates/`.
- **Approval enforcement is upstream-only.** See §3.3.

Non-goals for this slice:

- Legal research / research trait (later).
- Local template authoring or template versioning.
- Local approval or rejection of drafts (LegalX UI only — §3.3).
- Downloading, storing, or transforming artifact bytes.
- Any DocGen capability for `portal-readonly` plans.
- A local approval-state check in `docgen_generate_document` (see §3.3).

## 2. Ownership

| Concern | Owner |
|---|---|
| Templates | LegalX (`docgen_list_templates`) |
| Research | LegalX (later trait; out of this slice) |
| Approval / review state machine | LegalX / `app-legalx` (upstream) |
| Editable DOCX editing, save, versioning | Linchpin (WordCraft handoff, §5) |
| Entitlement gating | Linchpin via `crates/auth-client` (§6) |
| Guard on facts | Linchpin, on serialized facts JSON (§4.4) |

Linchpin is a thin client over the seven DocGen tools in
`~/sites/mcp-legalx/src/docgen_tools.py` (264 lines, local code):

1. `docgen_list_templates(matter_id: str | None = None)` — `docgen:draft`
2. `docgen_create_draft(template_id: str, facts: dict, output_format: str = "docx")` — `docgen:draft`
3. `docgen_get_draft_status(document_id: str)` — `docgen:draft`
4. `docgen_assemble_draft(document_id: str)` — `docgen:draft`
5. `docgen_submit_for_review(document_id: str)` — `docgen:draft`
6. `docgen_generate_document(document_id: str)` — `docgen:generate`
7. `docgen_get_artifact_url(document_id: str)` — `docgen:generate`

All tools are thin HTTP proxies to `app-legalx` with a 30 s timeout
(`DOCGEN_TIMEOUT = 30.0`), return `{<key>: <upstream json>, "disclaimer": …}`
on success, `_upstream_error` on HTTP ≥ 400, and `docgen_unreachable` on
exceptions. Response bodies are raw upstream JSON with no local schema
validation — response schemas are open questions (§8), not pinned here.

## 3. Request / provenance model

### 3.1 Request flow

1. List templates (`docgen_list_templates`).
2. Create a draft with `template_id`, `facts`, and `output_format` (default
   `docx`) (`docgen_create_draft`).
3. Poll `docgen_get_draft_status` for state; assemble with
   `docgen_assemble_draft`.
4. Submit for review with `docgen_submit_for_review` (hardcoded upstream
   `{"action": "submit"}`).
5. After upstream human approval, generate with `docgen_generate_document`.
6. Retrieve the artifact as `ArtifactUrl { url, expires_at }` with
   `docgen_get_artifact_url`.

### 3.2 Citations and provenance

- Citations returned by LegalX are preserved verbatim through the handoff;
  Linchpin must not rewrite, drop, or re-rank them.
- Unverified results are labelled as unverified at the point of display and
  must not be presented as verified.
- The user reviews content before it is inserted into a document; nothing
  is auto-inserted on the user's behalf.

### 3.3 Approval enforcement — upstream only

Approval happens only in the LegalX UI. No DocGen tool accepts an
approve/reject parameter, and `docgen_submit_for_review` hardcodes
`action=submit` (`docgen_tools.py:210`). **Do not re-assert local
enforcement:** `docgen_generate_document` performs **no local
approval-state check** — it POSTs `/generate` unconditionally after the
capability gate (`docgen_tools.py:220-235`). Enforcement of "generate only
after a human approval state" is delegated entirely to the upstream
`app-legalx` state machine. This spec therefore requires only the upstream
contract: `/generate` for an unapproved draft must return an upstream
4xx/error, which Linchpin surfaces as-is. That contract is currently
unverifiable (service not deployed) — see §8, question 1.

## 4. Auth model

### 4.1 Per-user / business authorization

Authorization is per-user and per-business: the caller's plan is checked
via `get_request_plan()` against `PLAN_CAPABILITIES` by
`_check_docgen_access` (`docgen_tools.py:46-69`) before any upstream call.
Intended tiers (not currently granted): `docgen:draft` = standard+,
`docgen:generate` = premium. No plan currently grants either capability.

### 4.2 Credential storage

Upstream calls use `_headers()` (`docgen_tools.py:76-118`): `x-docgen-secret`
and `x-docgen-workspace`. `DOCGEN_BASE_URL` / `DOCGEN_SECRET` /
`DOCGEN_WORKSPACE` default to `""` and `_configured()` / `_workspace()`
raise `RuntimeError` if unset (`docgen_tools.py:76-90`). Secrets are
server-side configuration only — never shipped to the client, never logged.

### 4.3 Workspace credential sufficiency

**The workspace credential is not sufficient by itself.** It identifies the
workspace to `app-legalx` and is shared by all callers in that workspace;
it carries no per-user or per-business authorization. Per-user authorization
comes from the plan/capability check in §4.1, and per-user identity must
travel with the request from Linchpin's auth layer (§6). A request bearing
only a valid workspace credential must not be treated as authorized.

### 4.4 Data transfer and guard

Facts are sent upstream as JSON in the `docgen_create_draft` payload
(`{"templateId", "facts", "outputFormat"}`). The guard inspects the
**serialized facts JSON** — the exact bytes/payload sent upstream — so
anything that would be transmitted is what gets checked. Guard rejection
blocks the upstream call; it is not a post-hoc warning.

### 4.5 Revocation

Revocation is upstream: removing a capability from `PLAN_CAPABILITIES` or
unsetting `DOCGEN_*` configuration immediately denies or errors all DocGen
calls. Linchpin must fail closed on any auth/config error (§6) and must not
cache authorization decisions across requests.

## 5. WordCraft handoff

When a generated artifact is opened in WordCraft:

- **File identity:** the artifact is identified by `document_id` plus the
  `ArtifactUrl { url, expires_at }`; expiry is surfaced to the user and an
  expired URL triggers a fresh `docgen_get_artifact_url` call, never a
  stale fetch.
- **Versioning:** each handoff creates a new Linchpin-side version; the
  upstream `document_id` is retained as provenance on every version.
- **Export:** export is from the Linchpin-side editable DOCX, not from the
  upstream artifact.
- **Failed-save recovery:** a failed save leaves the previous version
  intact and retryable; partial writes are discarded, never promoted.
- **No silent overwrite:** saving over an existing version requires an
  explicit user action; the system never overwrites a version without
  confirmation.

## 6. Entitlement seam

- Module gating goes through `crates/auth-client`. The `ee/crates/docgen`
  crate must not implement its own plan/capability logic.
- **Fail-closed:** any auth-client error, missing capability, or unknown
  plan denies access. There is no default-allow path.
- The seam maps to the upstream capabilities `docgen:draft` and
  `docgen:generate`; until the service deploys and capabilities are granted
  (`config.py:253-254` gives the re-enable recipe), all DocGen entry points
  are unreachable and must stay hidden from users.

## 7. Acceptance cases (synthetic, mapped to Task 6)

All cases are synthetic/local only — no live documents, no live LegalX
calls. Task 6 implements these as tests against mocked upstream behaviour.

1. Draft-only plan can list templates, create a draft, check status,
   assemble, and submit for review; generate and artifact retrieval are
   denied.
2. Full plan can generate and retrieve `ArtifactUrl { url, expires_at }`;
   the artifact is never returned as bytes.
3. No tool or path emits approve/reject; submit always sends
   `action=submit`.
4. `docgen_generate_document` performs no local approval-state check; an
   upstream 4xx for an unapproved draft is surfaced unchanged.
5. Guard rejection on serialized facts JSON blocks the upstream call.
6. Expired artifact URL triggers a fresh `docgen_get_artifact_url` call.
7. Failed save preserves the previous version; save never silently
   overwrites.
8. Auth-client error or unknown plan fails closed (denied, not allowed).
9. Unset `DOCGEN_*` configuration errors instead of calling upstream.
10. Citations are preserved verbatim; unverified results are labelled;
    nothing is auto-inserted without user review.

## 8. Open questions (blocking re-verification on deployment)

From Task 1 evidence — resolve against the deployed service before
Tasks 3–6 are considered done:

1. Upstream state machine: exact `reviewState` values, transitions, and the
   error returned by `/generate` for an unapproved draft.
2. Response schemas for `templates`, `draft`, `assembly`, `review`,
   `generation`, `artifact` (signed-URL expiry, format fields).
3. Re-enable plan: which plans get `docgen:draft` / `docgen:generate` on
   deployment; whether `portal-readonly` should ever generate (currently no).
4. Whether `docgen_get_artifact_url` should require `docgen:generate` or a
   separate capability.
5. Deployment date / `DOCGEN_BASE_URL` value — needed before any synthetic
   live exercise.
6. Research-slice (Slice 2, §9): deployed research tool catalogue and
   response schemas; whether research queries pass the `linchpin-guard`
   pipeline and under what entitlement mapping (caselaw plan tiers in
   `cases_tools.py` are server-side; the Linchpin-side seam is undecided).
7. Docgen workspace isolation: code uses `DOCGEN_WORKSPACE`
   (`config.py:248`, `docgen_tools.py:87-89`); the 2026-09-28 plan doc says
   all callers share `DOCGEN_WORKSPACE_ID` per deployment. Confirm the
   current variable/name and whether per-user/per-firm workspaces exist
   before Slice 2 generation is exposed to multi-user workspaces.

## 9. Slice 2 — research (gated, not in v1)

Adopted from the run-11 connector spec, corrected against the checkout.
Slice 2 is read-only legal research from the workspace right-panel Tools
surface. It starts only after (a) A0-style deployed-contract verification
for the research tools (see §8.6) and (b) owner approval of this section.
It does **not** change the generation-first order in §1.

- **Connector shape:** Linchpin as outbound MCP *client* (EE-gated, same
  home as `ee/crates/docgen` unless §6.1 is re-decided), hard-coded
  allowlist of research reads only (`src/cases_tools.py`:
  `search_cases`, `get_case`, `get_full_brief`, `find_precedents`, etc.;
  `src/legislation_tools.py`, `src/clause_tools.py`,
  `src/pleadings_tools.py`, `src/cross_tools.py`). DocGen tools are
  excluded until generation is separately enabled. Non-allowlisted tools
  are denied client-side and logged.
- **Guard + entitlement:** research queries pass the same fail-closed
  `linchpin-guard` pipeline and `crates/auth-client` entitlement seam as
  §4.4/§6 (pending §8.6 confirmation of the mapping). No default-allow.
- **Rendering/provenance:** every result carries `disclaimer`, `caseURL`
  (or explicit `null` only for the three named P1 exemptions in
  `docs/mcp-response-shapes.md:33`), and coverage state
  (`briefed` / `unbriefed` / CanLII metadata). A persistent
  "Retrieved ≠ verified currency / applicability / legal approval"
  marker is required. Denied, unavailable, no-match, and ambiguous
  responses render as distinct non-success states — never as empty
  success, never fabricated.
- **Insert requires explicit review:** the connector proposes an insertion
  (citation + pinpoint + source record); the user accepts or rejects.
  No auto-insert; rejection makes no edit; acceptance is undoable and
  survives DOCX save/reopen; insertion into a switched/stale document is
  refused.
- **Data transfer:** only the user's explicit query text (and, with
  explicit consent, a short non-identifying matter summary). Never the
  open document or document bytes, implicitly or otherwise. Per-user
  OAuth 2.1 PKCE via Logto; the `PORTAL_SECRET_KEY` portal path is not
  reused for workspace users. Disconnect revokes the stored token and
  clears cached results; revocation failure is reported, not hidden.
  No credentials in logs or access events.
- **Acceptance (synthetic only, added to §7 when Slice 2 is approved):**
  result carries source/`caseURL`/coverage/disclaimer with unverified
  marking; denied/unavailable/no-match render distinctly; insert needs
  explicit accept, is undoable, survives save/reopen; disconnect revokes
  and fails closed; canary-string end-to-end run proves no document
  bytes or identifying data leave the client except via an explicit,
  labeled transfer.
