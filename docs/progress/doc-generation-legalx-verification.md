# Doc-generation: LegalX docgen contract verification

Date: 2026-12-22
Status: **Local-code evidence only — provisional. Deployed service not available (see Blocker).**
Scope: static inspection only. No network calls, no live LegalX calls, no live client documents, synthetic/local only. LegalX checkout read-only: `~/sites/mcp-legalx` at `5e7cff9`. This repo: `feat/documents` at `7bb7f30`.

## Blocker (hard)

The deployed `app-legalx` DocGen service is **not deployed**. Evidence, `~/sites/mcp-legalx/src/config.py:250-255`:

> # Capabilities deliberately granted to no plan, so filter_tools_list removes
> # their tools from every tools/list.
> # DocGen is hidden for the pilot: the app-legalx DocGen service (DOCGEN_BASE_URL)
> # is not deployed. To re-enable, add "docgen:draft" (standard, premium, team) and
> # "docgen:generate" (premium, team) back to PLAN_CAPABILITIES and drop them here.
> HIDDEN_CAPABILITIES: frozenset[str] = frozenset({"docgen:draft", "docgen:generate"})

Consequences:

- No plan in `PLAN_CAPABILITIES` (`config.py:68-152`) grants `docgen:draft` or `docgen:generate`, so all 7 tools are filtered from every `tools/list` — `HIDDEN_CAPABILITIES` (`config.py:255`) combined with `filter_tools_list=True` in the `GatingConfig` wiring at `~/sites/mcp-legalx/src/gating_setup.py:72` — and `_check_docgen_access` would deny every caller.
- `DOCGEN_BASE_URL` / `DOCGEN_SECRET` / `DOCGEN_WORKSPACE` default to `""` (`config.py:246-248`); `_configured()` / `_workspace()` raise `RuntimeError` if unset (`docgen_tools.py:76-90`).
- Live synthetic exercise is therefore impossible and was not attempted. Local-checkout behaviour is **not** deployed evidence.
- Task 2's spec is written against this local code contract and must be marked **provisional** until the service deploys. This blocker is a spec precondition for Task 2.

## Catalogue (local code)

Source: `~/sites/mcp-legalx/src/docgen_tools.py` (264 lines). Module docstring: "DocGen MCP tools (7 tools), thin HTTP proxy to app-legalx… No business logic here — all state machine, review gate, and artifact policy live in app-legalx." All tools use `DOCGEN_TIMEOUT = 30.0`, send `_headers()` (`x-docgen-secret` + `x-docgen-workspace`, built in `_headers()`/`_configured()`/`_workspace()`, `docgen_tools.py:76-118`), and return `{"<key>": <upstream json>, "disclaimer": DISCLAIMER}` on success, `_upstream_error` on HTTP ≥ 400, `_http_error` (`docgen_unreachable`) on exceptions. Every tool first calls `_check_docgen_access(tool_name)` (`docgen_tools.py:46-69`), which looks up `DOCGEN_TOOL_CAPABILITY` and checks the caller's plan via `get_request_plan()` against `PLAN_CAPABILITIES`; unmapped tools are ungated (none here are).

| # | Tool | Signature | Upstream | Returns key | Capability (`config.py:258-268`) |
|---|---|---|---|---|---|
| 1 | `docgen_list_templates` | `(matter_id: str \| None = None)` | `GET {base}/api/documents/templates?matterId=` | `templates` | `docgen:draft` |
| 2 | `docgen_create_draft` | `(template_id: str, facts: dict, output_format: str = "docx")` | `POST {base}/api/documents` `{"templateId", "facts", "outputFormat"}` | `draft` | `docgen:draft` |
| 3 | `docgen_get_draft_status` | `(document_id: str)` | `GET {base}/api/documents/{document_id}` | `draft` | `docgen:draft` |
| 4 | `docgen_assemble_draft` | `(document_id: str)` | `POST {base}/api/documents/{document_id}/assemble` | `assembly` | `docgen:draft` |
| 5 | `docgen_submit_for_review` | `(document_id: str)` | `POST {base}/api/documents/{document_id}/review` `{"action": "submit"}` | `review` | `docgen:draft` |
| 6 | `docgen_generate_document` | `(document_id: str)` | `POST {base}/api/documents/{document_id}/generate` | `generation` | `docgen:generate` |
| 7 | `docgen_get_artifact_url` | `(document_id: str)` | `GET {base}/api/documents/{document_id}/artifact` | `artifact` | `docgen:generate` |

Exported as `DOCGEN_TOOLS` (`docgen_tools.py:256-264`), registered in `server.py:126` and gated via `gating_setup.py:53,65`.

Intended tiers (per `config.py:259-267` comments, not currently granted): `docgen:draft` = standard+ (drafting workflow); `docgen:generate` = premium (generation + artifact retrieval).

## Approval-gate evidence

Verified by static inspection (grep for `approve`/`reject` and `"action"` literals; only occurrences are docstrings/guidance and the single `"action": "submit"`):

- Module header (`docgen_tools.py:9-12`): "MCP callers may submit drafts for review but can NEVER approve or reject. Approval happens only in the LegalX UI. submit_for_review hardcodes action=submit and no tool in this module can emit approve/reject."
- The only review payload in the module is `json={"action": "submit"}` (`docgen_tools.py:210`).
- `DOCGEN_RESPONSE_GUIDE` (`docgen_tools.py:34-39`): "Drafts must be approved by a human lawyer in the LegalX portal before generation. Never claim a document is approved or generated without confirming via docgen_get_draft_status."
- No tool accepts an approval/rejection parameter; human approval stays in the LegalX UI — MCP cannot approve/reject. **Confirmed in code.**

Caveat — where the generate guard lives: `docgen_generate_document` (`docgen_tools.py:220-235`) performs **no client-side approval-state check**; it POSTs `/generate` unconditionally after the capability gate. The docstring says "Submit an approved draft…", but enforcement of "only after a human approval state" is delegated entirely to the upstream `app-legalx` state machine (per module docstring, lines 4-7). Task 2 must not assert a local guard exists; it must require the upstream 4xx/error contract for unapproved drafts, which is currently unverifiable (Blocker).

## Synthetic run results

**None run by this task.** No network calls were made (task constraint and Blocker). The only verification performed was static: file reads, grep for approve/reject/action literals, and extraction of the 7 `httpx` call sites. No synthetic fixture was substituted for deployed behaviour.

Correction (fix round 1): a local test harness does exist — `~/sites/mcp-legalx/tests/test_docgen_tools.py` (222 lines), with mocked-`httpx` tests covering: tool-list registration (7 tools), no tool emitting approve/reject, the review gate (`submit_for_review` always sends `action=submit`), capability gating (generate blocked for a draft-only plan, allowed for a full plan, via test-only plans injected into `PLAN_CAPABILITIES`), endpoint mapping and header forwarding (`x-docgen-secret`), upstream error passthrough, and network-error → `docgen_unreachable`. These are unit tests against mocked `httpx`, not live/synthetic exercise of the deployed service, so the Blocker above stands.

## Discrepancies / deployed-vs-local

1. **Hidden, not merely undeployed:** tools are absent from `tools/list` via `HIDDEN_CAPABILITIES` (`config.py:255`) together with `filter_tools_list=True` in the `GatingConfig` wiring (`gating_setup.py:72`), not just unreachable — a client cannot even discover them.
2. **Intended vs actual tiers:** `DOCGEN_TOOL_CAPABILITY` implies standard+/premium, but no plan grants either capability; the comment at `config.py:253-254` gives the re-enable recipe.
3. **Generate guard location:** approval enforcement is upstream-only in the local code (see Caveat above); the brief's phrasing "only callable after a human approval state" describes intended upstream behaviour, not a verifiable local guard.
4. **Response shapes are pass-through:** all success bodies are raw upstream JSON under a single key; no local schema validation — Task 2 cannot pin response schemas from local code alone.
5. **Timeout/error surface is local:** `DOCGEN_TIMEOUT = 30.0`, `docgen_unreachable` on any exception, `docgen_upstream_error` on ≥400 — these are the only locally evidenced behaviours.

## Open questions for Task 2

1. Upstream state machine: exact `reviewState` values, transitions, and the error returned by `/generate` for an unapproved draft.
2. Response schemas for `templates`, `draft`, `assembly`, `review`, `generation`, `artifact` (signed-URL expiry, format fields).
3. Re-enable plan: which plans get `docgen:draft` / `docgen:generate` on deployment, and whether `portal-readonly` should ever generate (currently no).
4. Whether `docgen_get_artifact_url` should require `docgen:generate` or a separate capability.
5. Deployment date / `DOCGEN_BASE_URL` value — needed before any synthetic live exercise.
