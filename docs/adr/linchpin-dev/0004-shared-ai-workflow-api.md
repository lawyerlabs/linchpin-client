# ADR 0004: Run named AI workflows through a standalone service

**Status:** Proposed

**Tracks:** [#39](https://github.com/lawyerlabs/linchpin-dev/issues/39)

## Context

Linchpin Docs, Sign, and the main Linchpin app need to run different AI workflows under firm policy. Docs and Sign must not require the main app to be installed. The main app already has a `WorkspaceCompleter` and provider tests; DraftXSpace has document suggestion and targeting tests. The shared API should reuse what fits without inheriting the Matter Assistant's tools, chat history, or licensing.

## Decision

Own the service and its contract in private `linchpin-dev`. Start with one service instance bound to one firm deployment. Each workflow has a stable name and a versioned input/result schema. The service owns validation, workflow instructions, and model execution; the product owns context selection, user review, and any changes to a document, matter, or signing state. Callers cannot provide system prompts, provider endpoints, model overrides, or arbitrary tools through this API.

### Caller identity and provider approval

- For the initial server-to-server path and test caller, use a separate revocable service credential per caller over TLS outside local tests. Service-side configuration binds that credential to the deployment's firm, the calling app, and allowed workflows. Do not accept a firm or app identity from the request body. A missing, invalid, revoked, or out-of-scope credential must not reach a provider. This design does not put shared server credentials in a desktop build; desktop user identity and access remain part of [#18](https://github.com/lawyerlabs/linchpin-dev/issues/18).
- A firm administrator approves a provider configuration for each enabled workflow. The configuration determines the provider, model, and credential; secrets stay server-side. If there is no approved configuration or the provider fails, return an error rather than falling back to another provider.
- The product shows what will be sent and the approved provider's name before the user invokes a labeled action. That action is sufficient; no second prompt. Expose the provider label and an opaque policy revision from authenticated service configuration. Require that revision on execution and reject a stale revision before calling the model, so an old label cannot authorize a request to a newly configured provider.
- `rewrite-selection` may send unredacted selected text from real documents to the firm-approved provider, including an approved cloud provider. Do not send the rest of the document. No background submissions or whole-document uploads. Automated redaction and anonymization are deferred; do not describe submitted text as anonymized.
- Do not store workflow inputs or results as conversation history, or put them in logs, traces, or error responses. Log only operational metadata such as request ID, firm/app, workflow, provider configuration ID, outcome, and latency, under the deployment's log retention policy. The firm must evaluate provider-side handling and retention as part of approval; service-side logging rules do not control the provider's retention.

### Example contract

`POST /v1/workflows/{workflow}/runs` returns a synchronous typed result for these examples. The credential is sent separately from the body. Workflow-specific fields belong inside `input`; `policy_revision` is a check against current configuration, not a provider selector. The names and JSON below are design examples for review.

**`rewrite-selection` — first implementation**

```text
Request: {"policy_revision":"p3","input":{"text":"Please kindly reply by Friday.","goal":"make-concise"}}
Result:  {"result":{"suggested_text":"Please reply by Friday."}}
```

Docs keeps document and selection identity locally. It rejects a stale target and applies a suggestion only after review; the service never receives a document handle or applies the edit.

**`summarize-matter-notes` — design check only**

```text
Request: {"policy_revision":"p8","input":{"notes":[{"id":"n1","text":"The parties agreed to a Friday call."}]}}
Result:  {"result":{"summary":"The parties agreed to a Friday call.","source_ids":["n1"]}}
```

The caller supplies only notes it is allowed to share. The service does not look up matters, and a result may refer only to identifiers supplied in the request. This example does not approve processing real matter notes.

Distinguish invalid input, authentication/permission failure, stale policy, missing provider approval, and provider failure or timeout. Return stable error codes without echoing input or provider internals. Validation, identity, and policy failures must produce zero provider calls.

## Alternatives and consequences

- Hosting the API in the main app would reuse more of its runtime but would prevent standalone Docs and Sign deployments. Extract only provider plumbing and tests that fit; leave Matter Assistant behavior where it is.
- A generic chat or prompt endpoint would be quicker to expose but would let callers bypass workflow-specific schemas and provider policy. Named workflows make permissions and failure cases testable at the cost of adding a contract per workflow.
- A standalone service introduces an authentication and deployment boundary. Start with one firm and one workflow; no cross-firm hosting model, shared conversation store, general agent runtime, or automatic edits in this slice.

## Verification and next steps

[#40](https://github.com/lawyerlabs/linchpin-dev/issues/40) proves `rewrite-selection` with a test caller, synthetic text, and a fake provider. Verify that a mismatched firm, unauthorized workflow, missing approval, or stale policy invokes the provider zero times. [#41](https://github.com/lawyerlabs/linchpin-dev/issues/41) verifies the same contract with one approved test provider using synthetic text only. Review the main app's `WorkspaceCompleter` for reuse once the contract is agreed, and use DraftXSpace's stale-target cases for the later Docs integration in [#19](https://github.com/lawyerlabs/linchpin-dev/issues/19). This ADR does not change that integration's sequencing or authorize live client-data use during verification.
