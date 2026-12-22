# Document generation — scaffold plan

> **Execution annotation (2026-12-22):** Tasks 1–2 complete and reviewed clean.
> - Task 1 (commit `8cefd05`): verification fragment written; fix round 1 addressed a false "no test harness" claim (`tests/test_docgen_tools.py` exists) and the `gating_setup.py:72` citation.
> - Task 2 (commit `356417d`): provisional spec drafted; review PASS/PASS.
> - **GATE:** Tasks 3–6 blocked until the spec-only PR is merged (owner approval).
> - **Decisions (grill round 1):** generation-only first slice; LegalX templates only; `ArtifactUrl` (URL, not bytes); guard inspects serialized facts JSON; `ee/crates/docgen`; DocGen service not deployed → spec provisional, approval enforcement upstream-only.
> - **Rulings:** subagents draft+commit only, no PR/push (owner-approval gate is a shared-branch side effect). `FailMode::FailClosed` (not `Closed`) verified in `linchpin-guard`.
> - **Deferred minors:** spec:12 `config.py` line ref (252 vs evidence 255); §4.3 shared-credential mechanism is inference; §3.2/§4.5/§5 are unevidenced design — owner review venue.
> Full ledger: `.superpowers/sdd/doc-generation-scaffold/progress.md` (scratch; git history is the record).

> **For agentic workers:** Execute task-by-task; each task ends with a testable deliverable and a commit. Tasks 1–2 are gates: no crate code until the LegalX contract is verified and the tech spec is approved.

**Goal:** Scaffold the Linchpin document-generation vertical — a guarded `ee/crates/docgen` crate with a LegalX client trait, a WordCraft handoff type, and synthetic acceptance cases — so the first real slice can be built without re-deciding ownership, approval, or save semantics.

**Architecture:** Mirror `ee/crates/assistant`: a pure workflow core (no HTTP client, no provider) that consumes a caller-supplied `linchpin-guard` pipeline and a caller-supplied `LegalXClient` trait. LegalX owns research, templates, and the human-approval gate; Linchpin owns the editable DOCX in WordCraft and never writes over a local draft. The crate produces a reviewable `GenerationRequest` / `Handoff` only; persistence, UI, and the MCP server are later plans.

**Tech stack:** Rust 2024 workspace (edition 2024, rust 1.95), `linchpin-guard` git-pinned at `42fdfd54` (linchpin-libs `main`), `serde`/`serde_json` workspace deps. No new crates.

**Spec:** To be written in Task 2 as `docs/specs/doc-generation.md`, from `lawyerlabs/linchpin-ops` issue #34. This plan argues from #34 and from `docs/specs/chat-surface.md` §1/§5 (reviewable drafts, no automatic updates) and `PRODUCT.md` Docs row (DOCX is the editable source of truth).

## Global constraints

- No live LegalX calls, no live client documents, no deployment approval implied (issue #34).
- Human approval stays in the LegalX UI: MCP can submit for review but cannot approve or reject (`mcp-legalx/src/docgen_tools.py`, module header). Never bypass it.
- Never silently overwrite a local draft; failed saves must be recoverable.
- Outputs are reviewable drafts only — never an automatic matter or document update (chat-surface spec §1).
- No cloud model, remote OCR, or implicit fallback. Guard runs before any model or LegalX call; guard failure is fail-closed.
- Synthetic fixtures only; no document text in logs.
- Branch from current `dev`, target `dev`. EE crates stay under `ee/` (proprietary licence boundary).

## File structure

| File | Responsibility |
|---|---|
| `docs/specs/doc-generation.md` | Tech spec (Task 2 gate) |
| `docs/progress/doc-generation-legalx-verification.md` | Task 1 evidence |
| `ee/crates/docgen/Cargo.toml` | Crate manifest, guard + serde only |
| `ee/crates/docgen/src/lib.rs` | Module root, public re-exports |
| `ee/crates/docgen/src/request.rs` | `GenerationRequest`, limits, provenance types |
| `ee/crates/docgen/src/client.rs` | `LegalXClient` trait + error type (no HTTP) |
| `ee/crates/docgen/src/handoff.rs` | `Handoff` / `HandoffError` — WordCraft save contract |
| `ee/crates/docgen/src/workflow.rs` | Guarded orchestration: request → submit → poll → handoff |
| `ee/crates/docgen/tests/it/main.rs` | Integration tests with fake client + fake guard |
| `investigations/doc-generation-acceptance-v1/EVIDENCE.md` | Synthetic acceptance evidence (Task 6) |

---

## Task 1: Verify the LegalX docgen contract (synthetic only)

**Files:**
- Create: `docs/progress/doc-generation-legalx-verification.md`

**Interfaces:**
- Produces: verified tool catalogue (names, schemas, access tiers), approval-gate behaviour, and the deployed-vs-local discrepancy list consumed by Task 2.

- [x] **Step 1: Record the local catalogue**

  In `~/sites/mcp-legalx/src/docgen_tools.py` (7 tools, thin proxy to `app-legalx`):
  `docgen_list_templates`, `docgen_create_draft`, `docgen_get_draft_status`,
  `docgen_assemble_draft`, `docgen_submit_for_review`, `docgen_generate_document`,
  plus the artifact-retrieval tool. Record each signature, the
  `DOCGEN_TOOL_CAPABILITY` gate, and the shared workspace-credential header
  (`_headers`/`_workspace`).

- [x] **Step 2: Confirm the approval gate in code**

  Verify no tool in `docgen_tools.py` can emit approve/reject, and that
  `docgen_generate_document` is only callable after a human approval state.
  Quote the guard lines in the progress fragment.

- [x] **Step 3: Record the deployment status**

  The deployed `app-legalx` DocGen service is **not deployed** — verified
  2026-12-22 in `~/sites/mcp-legalx/src/config.py:252-253` ("DocGen is
  hidden for the pilot: the app-legalx DocGen service (DOCGEN_BASE_URL)
  is not deployed"). Live synthetic exercise is therefore impossible.
  Record this as a hard blocker: Task 2's spec is written against the
  local code contract and marked provisional until the service deploys.
  Do not substitute local-checkout behaviour for deployed evidence, and
  do not attempt live calls with real or synthetic credentials.

- [x] **Step 4: Write the fragment and commit**

  `docs/progress/doc-generation-legalx-verification.md` with: catalogue table,
  gate evidence, synthetic run results, discrepancies, open questions for
  Task 2. Commit: `docs(docgen): record LegalX docgen contract verification`.

**Exit:** The contract is evidenced, not assumed. If Step 3 cannot run,
the plan stops here and Task 2 records the blocker as a spec precondition.

---

## Task 2: Write the tech spec (gate — owner approval required)

**Files:**
- Create: `docs/specs/doc-generation.md`

**Interfaces:**
- Consumes: Task 1 evidence.
- Produces: the spec Tasks 3–6 implement; first-slice decision (research,
  generation, or both) recorded in §1.

- [x] **Step 1: Draft the spec** with sections: §1 first slice (generation
  only — decided; research is a later trait) + non-goals;
  §2 ownership (LegalX: templates/research/approval; Linchpin: editable
  DOCX, save, versioning); §3 request/provenance model (citations preserved,
  unverified results labelled, user review before insert); §4 auth model
  (per-user/business authorization, credential storage, revocation, data
  transfer — state explicitly whether the workspace credential is sufficient
  or not, from Task 1 evidence); §5 WordCraft handoff (file identity,
  versioning, export, failed-save recovery, no silent overwrite); §6
  entitlement seam (module gate via `crates/auth-client`, fail-closed);
  §7 acceptance cases (synthetic, mapped to Task 6).

- [x] **Step 2: Owner approval**

  Open a PR for the spec only. Do not start Task 3 until the PR is merged.
  Record the decision on the first-slice question in the PR description.

- [x] **Step 3: Commit** `docs(docgen): add document generation tech spec`.

---

## Task 3: Scaffold `ee/crates/docgen` with request types

**Files:**
- Create: `ee/crates/docgen/Cargo.toml`, `ee/crates/docgen/src/lib.rs`, `ee/crates/docgen/src/request.rs`
- Modify: root `Cargo.toml` (`members` — append `"ee/crates/docgen"`)
- Test: `ee/crates/docgen/tests/it/main.rs`

**Interfaces:**
- Produces: `GenerationRequest { request_id: String, matter_ref: String, template_id: String, facts: serde_json::Value, requested_by: String }`, `Provenance { source: String, verified: bool }`, `MAX_FACTS_BYTES: usize = 64 * 1024`, `MAX_TEMPLATE_ID_CHARS: usize = 128`.

- [ ] **Step 1: Write the failing test** — construct a request, assert
  oversized `facts` (`> MAX_FACTS_BYTES` serialized) is rejected by
  `GenerationRequest::validate()` and that a valid request round-trips
  through `serde_json`.

- [ ] **Step 2: Run it** — `cargo test -p linchpin-docgen` — expect FAIL
  (crate does not exist).

- [ ] **Step 3: Create the crate** — manifest mirrors `ee/crates/assistant/Cargo.toml`
  (`name = "linchpin-docgen"`, `version = "0.1.0"`, `publish = false`,
  `license-file = "../../LICENSE"`, deps: `linchpin-guard.workspace = true`,
  `serde.workspace = true`, `serde_json.workspace = true`), `[[test]]`
  `name = "it"`. Implement `request.rs` with the types above; `validate()`
  returns `Result<(), DocgenError>` with variants `FactsTooLarge`,
  `TemplateIdTooLong`, `EmptyMatterRef`.

- [ ] **Step 4: Run tests** — expect PASS. `cargo check -p linchpin-docgen`.

- [ ] **Step 5: Commit** `feat(docgen): scaffold crate with generation request types`.

---

## Task 4: `LegalXClient` trait + guarded workflow

**Files:**
- Create: `ee/crates/docgen/src/client.rs`, `ee/crates/docgen/src/workflow.rs`
- Modify: `ee/crates/docgen/src/lib.rs` (re-exports)
- Test: `ee/crates/docgen/tests/it/main.rs` (extend)

**Interfaces:**
- Consumes: Task 3 types; `linchpin_guard::{Pipeline, GuardRequest, Decision, FailMode}`.
- Produces: `trait LegalXClient { fn create_draft(&self, req: &GenerationRequest) -> Result<DraftRef, ClientError>; fn status(&self, draft: &DraftRef) -> Result<DraftStatus, ClientError>; fn submit_for_review(&self, draft: &DraftRef) -> Result<(), ClientError>; fn artifact_url(&self, draft: &DraftRef) -> Result<ArtifactUrl, ClientError>; }`,
  `enum DraftStatus { PendingReview, Approved, Rejected, Generated }`,
  `struct ArtifactUrl { url: String, expires_at: Option<String> }` (mirrors the real `docgen_get_artifact_url`; the scaffold never downloads bytes — the WordCraft consumer owns fetching, credential handling, and expiry),
  `struct Workflow<C: LegalXClient> { pipeline: Pipeline, client: C }`,
  `Workflow::run(&self, req: GenerationRequest) -> Result<RunOutcome, RunError>`.
  No HTTP implementation — a fake client lives in the tests only.

- [ ] **Step 1: Write failing tests** with a fake client and a deny-all
  pipeline: (a) guard denial → `RunError::GuardDenied`, client never called;
  (b) guard allow + `PendingReview` → `RunOutcome::AwaitingReview` (no
  artifact URL requested); (c) `Approved` → `artifact_url` called, outcome
  `Ready(Handoff)`; (d) `Rejected` → `RunError::RejectedByReviewer`.

- [ ] **Step 2: Run** — expect FAIL (trait/workflow missing).

- [ ] **Step 3: Implement** `client.rs` (trait, `DraftRef { document_id: String }`,
  `ArtifactUrl`, `ClientError(String)`)
  and `workflow.rs`. `run()` order: `validate()` → build `GuardRequest`
  (role `User`, one message containing the serialized facts JSON — the
  untrusted input; identifiers are not guarded) → `pipeline.run`
  → on non-`Allow` return `GuardDenied` → `create_draft` → `submit_for_review`
  → `status` → map status as in the tests. No polling loop in the scaffold:
  one status read; callers re-invoke. Fail mode: `FailMode::FailClosed`
  (the guard's default — verify against `linchpin-guard` `pipeline.rs`).

- [ ] **Step 4: Run tests** — expect PASS. `cargo clippy -p linchpin-docgen --all-targets` clean.

- [ ] **Step 5: Commit** `feat(docgen): add LegalX client trait and guarded workflow`.

---

## Task 5: WordCraft handoff type

**Files:**
- Create: `ee/crates/docgen/src/handoff.rs`
- Modify: `ee/crates/docgen/src/lib.rs`
- Test: `ee/crates/docgen/tests/it/main.rs` (extend)

**Interfaces:**
- Consumes: Task 4 `ArtifactUrl`, `DraftRef`.
- Produces: `struct Handoff { draft: DraftRef, artifact_url: ArtifactUrl, provenance: Vec<Provenance>, review_required: bool }`,
  `Handoff::new(...) -> Result<Self, HandoffError>` rejecting an empty URL
  and empty provenance; `HandoffError::MissingArtifactUrl`,
  `HandoffError::MissingProvenance`. `review_required` is always `true` in
  the scaffold — the handoff is a draft, never an automatic save. DOCX
  format is verified by the WordCraft consumer on download (the URL carries
  no format), not here.

- [ ] **Step 1: Failing tests** — empty URL rejected; empty
  provenance rejected; valid URL + provenance → `review_required == true`.

- [ ] **Step 2: Run** — expect FAIL.

- [ ] **Step 3: Implement** `handoff.rs`. Document in the module doc that
  the WordCraft consumer must create a new local draft (never overwrite),
  and that failed saves surface `HandoffError` to the caller for retry.

- [ ] **Step 4: Run tests** — expect PASS.

- [ ] **Step 5: Commit** `feat(docgen): add WordCraft handoff type`.

---

## Task 6: Synthetic acceptance evidence

**Files:**
- Create: `investigations/doc-generation-acceptance-v1/EVIDENCE.md`

**Interfaces:**
- Consumes: Tasks 3–5 tests; spec §7 acceptance cases from Task 2.

- [ ] **Step 1: Run the full crate suite** — `cargo test -p linchpin-docgen`
  and record pass/fail per case in `EVIDENCE.md`, mapping each to the spec
  §7 case it proves.

- [ ] **Step 2: Record the non-goals check** — grep the crate for `reqwest`,
  `tokio`, HTTP calls: expect none. Confirm no live LegalX endpoint is
  referenced anywhere in `ee/crates/docgen/`.

- [ ] **Step 3: Commit** `docs(docgen): record scaffold acceptance evidence`.

**Exit:** Crate builds, tests pass, evidence maps to spec §7, and the crate
contains no network code. The first real slice (HTTP client, entitlement
gate wiring, WordCraft consumer, UI) is a separate plan against the merged
spec.

---

## Self-review

- **Spec coverage:** #34's design/verification bullets map to Task 1
  (catalogue, approval gate, synthetic lifecycle, credential isolation),
  Task 2 (first-slice decision, ownership, handoff, auth, spec-before-build),
  Tasks 3–5 (guarded core, trait, handoff), Task 6 (synthetic acceptance).
- **Placeholders:** none — every task names exact files, types, and commands.
- **Type consistency:** `GenerationRequest`, `DraftRef`, `DraftStatus`,
  `Artifact`, `Handoff`, `RunOutcome`/`RunError` are defined once (Tasks 3–5)
  and reused verbatim.
- **Scope:** scaffold only. No HTTP client, no MCP server, no UI, no
  WordCraft integration — each is a follow-on plan gated on the merged spec.
