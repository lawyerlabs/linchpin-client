# DocGen scaffold — synthetic acceptance evidence (Task 6)

- Date: 2026-12-21
- Branch / HEAD at verification: `feat/documents` @ `6e2393c`
- Spec: `docs/specs/doc-generation.md` §7 (acceptance cases 1–10)
- Scope: synthetic/local only. No live documents, no live LegalX calls.
  All tests use an in-process `FakeClient` (`ee/crates/docgen/tests/it/main.rs`)
  returning `https://example.invalid/…` URLs; there is no HTTP client.
- Verification command (run from repo root):

  ```
  cargo test -p linchpin-docgen
  ```

  Result: **15 passed, 0 failed** (0 unit tests, 15 integration tests in
  `tests/it/main.rs`, 0 doc-tests), exit code 0.

## Mapping: spec §7 cases → tests

Status key: **Covered** = a named test proves the case as written;
**Partial** = some sub-behaviour is tested, the case as written is not
fully proven; **Uncovered** = no test (and, where noted, no code) in the
scaffold proves it. Uncovered cases are deferred to the follow-on plan
(HTTP client, entitlement wiring, WordCraft consumer, UI) — they are
**not** claimed as passing here.

| # | §7 case | Status | Evidence |
|---|---|---|---|
| 1 | Draft-only plan: list/create/status/assemble/submit allowed; generate + artifact denied | **Uncovered** | No plan/entitlement code exists in the crate (spec §6 seam is `crates/auth-client`, not implemented here); `LegalXClient` has no `list_templates`/`assemble`/`generate` methods. `pending_review_awaits_review_without_artifact_url` proves only that a pending draft fetches no artifact URL. |
| 2 | Full plan can generate and retrieve `ArtifactUrl { url, expires_at }`; artifact never returned as bytes | **Partial** | `approved_returns_ready_handoff_with_artifact_url` and `generated_maps_to_ready_with_artifact_url` prove the workflow returns an `ArtifactUrl` (URL asserted; `expires_at` carried through the fixture but not asserted by the tests). Structural: `ArtifactUrl`/`Handoff` carry only a URL string — no bytes type exists. No plan gate proves the "full plan" half, and no `generate` call is modelled. |
| 3 | No tool/path emits approve/reject; submit always sends `action=submit` | **Uncovered** | `submit_for_review` is a parameterless trait method and the workflow calls it unconditionally; no approve/reject parameter exists in the crate. But there is no test asserting the upstream `action=submit` payload — that lives in the (absent) HTTP client. `rejected_returns_rejected_by_reviewer` only maps an upstream `Rejected` status. |
| 4 | `docgen_generate_document` does no local approval-state check; upstream 4xx surfaced unchanged | **Uncovered** | No generate method exists. `ClientError` is surfaced via `RunError::Client` (no test exercises a client error), and there is no local approval check in `Workflow::run` — but no test proves either property. |
| 5 | Guard rejection on serialized facts JSON blocks the upstream call | **Covered** | `guard_denial_returns_guard_denied_and_client_never_called` — deny-all pipeline on the serialized `facts` JSON returns `RunError::GuardDenied` with all four client counters at 0. Supporting: `invalid_request_fails_before_guard_and_client`, `fail_open_pipeline_is_rejected_before_any_client_call`. |
| 6 | Expired artifact URL triggers a fresh `docgen_get_artifact_url` call | **Uncovered** | `ArtifactUrl.expires_at` is carried through (`approved_…`, `handoff_*`), but nothing compares expiry or re-fetches. Expiry handling is a WordCraft-consumer concern (spec §5), not built. |
| 7 | Failed save preserves previous version; save never silently overwrites | **Uncovered** | Only the handoff contract is documented (`src/handoff.rs` module docs: consumer creates a new version, failed save leaves previous intact). No save/versioning code or test exists in the crate. |
| 8 | Auth-client error or unknown plan fails closed | **Partial** | Fail-closed is enforced at the guard layer: `fail_open_pipeline_is_rejected_before_any_client_call` (`Workflow::new` rejects `FailMode::FailOpen`) and `guard_denial_…`. No auth-client/plan code exists, so the plan half is unproven. |
| 9 | Unset `DOCGEN_*` configuration errors instead of calling upstream | **Uncovered** | No `DOCGEN_*` configuration is read anywhere in the crate (grep below). This is an HTTP-client/config concern for the follow-on plan. |
| 10 | Citations preserved verbatim; unverified labelled; nothing auto-inserted without review | **Partial** | `provenance_round_trips` (verbatim serde round-trip of `Provenance`) and `handoff_valid_requires_review` (`review_required == true` always) plus workflow synthesis of `Provenance { verified: false }` (unverified, not presented as verified). No citation payload is modelled, so verbatim-citation preservation and no-auto-insert are unproven. |

### Test inventory (all 15 passing)

Workflow / guard: `guard_denial_returns_guard_denied_and_client_never_called`,
`pending_review_awaits_review_without_artifact_url`,
`approved_returns_ready_handoff_with_artifact_url`,
`rejected_returns_rejected_by_reviewer`,
`invalid_request_fails_before_guard_and_client`,
`fail_open_pipeline_is_rejected_before_any_client_call`,
`generated_maps_to_ready_with_artifact_url`.
Request validation: `valid_request_passes_and_round_trips_through_serde_json`,
`oversized_facts_are_rejected`, `template_id_over_limit_is_rejected`,
`empty_matter_ref_is_rejected`.
Handoff / provenance: `provenance_round_trips`, `handoff_rejects_empty_url`,
`handoff_rejects_empty_provenance`, `handoff_valid_requires_review`.

## Non-goals / no-network check

Run from repo root:

```
grep -rnE 'reqwest|tokio|ureq|hyper|isahc' ee/crates/docgen/
# NO MATCHES

grep -rnE 'DOCGEN_|app-legalx' ee/crates/docgen/
# NO MATCHES
```

The only `https://` strings in the crate are the three
`https://example.invalid/doc-1.docx` fixtures in `tests/it/main.rs`
(never fetched). `Cargo.toml` dependencies are only `linchpin-guard`,
`serde`, and `serde_json` (all workspace). The crate is a pure
trait + validation core: callers supply the client and guard policy.

## Conclusion

The scaffold builds and all 15 synthetic tests pass. §7 case 5 is fully
covered; cases 2, 8, and 10 are partially covered; cases 1, 3, 4, 6, 7,
and 9 are uncovered because the HTTP client, entitlement wiring,
expiry handling, and WordCraft consumer they depend on are explicitly
out of this scaffold's scope (brief exit: "The first real slice …
is a separate plan against the merged spec"). Do not treat this
evidence as acceptance of the deployed DocGen behaviour — spec §8
open questions remain unresolved pending deployment.
