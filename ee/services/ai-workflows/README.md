# AI workflow service: local test fixture

This standalone Go service exercises `rewrite-selection` from [ADR 0004](../../docs/adr/linchpin-dev/0004-shared-ai-workflow-api.md). It binds only to loopback and uses one synthetic firm and caller. The default mode returns a fixed suggestion and makes no outbound calls. Do not send real document content or deploy this fixture as a production service.

From this directory, run `go test -race ./...`. To try the HTTP contract, run:

```sh
AI_WORKFLOWS_TEST_TOKEN=local-test-only go run .
```

Then, from another shell:

```sh
curl --fail-with-body http://127.0.0.1:8789/v1/workflows/rewrite-selection/runs \
  -H 'Authorization: Bearer local-test-only' \
  -H 'Content-Type: application/json' \
  --data '{"policy_revision":"test-revision","input":{"text":"Please kindly reply by Friday.","goal":"make-concise"}}'
```

Expected response: `{"result":{"suggested_text":"Please reply by Friday."}}`. A stale policy revision returns `409` with `stale_policy` and does not run the provider. The fixture never persists or logs the selected text or response. Production provider configuration and disclosure, and desktop authentication, are separate work.

## Composing the standalone service

The `workflow.NewPolicyHandler` seam serves the descriptor and run routes without pulling in the fixture executable. The service should create one `workflow.AdmissionGate` and one `internal/modelpolicy.Policy` per firm deployment. Pass the gate to the handler and hold that same gate when publishing changes to app grants, model policy, or provider connection state. Lookup, connection status, and binding resolution use only local state under the gate. A resolved rewrite captures the actual connection generation, model, and route; the handler releases the gate before invoking it. Provider testing and credential exchange must also run outside the gate.

The nested `adminui` module can import both packages because its module path is under the workflow module path. For a same-checkout build with no Go workspace or private module download, add the following to `adminui/go.mod` when wiring the service:

```go
require github.com/lawyerlabs/linchpin-dev/ee/services/ai-workflows v0.0.0
replace github.com/lawyerlabs/linchpin-dev/ee/services/ai-workflows => ..
```

Build from a pinned checkout containing both modules and include both in the build context. This keeps the fixture module at Go 1.22 and leaves the admin module's toolchain independent. The seam does not implement admin routes, catalog persistence, or provider credentials.

## Approved OmniRoute test

For [#41](https://github.com/lawyerlabs/linchpin-dev/issues/41), inject the approved test credential as `KEY_OMNIROUTE` through your local secret mechanism and start with `go run . -omniroute-test`. Keep `AI_WORKFLOWS_TEST_TOKEN` set to a separate local caller token. Reuse the curl example with `policy_revision` set to `omniroute-test-v1` and synthetic text only. A successful reply has the same `result.suggested_text` shape; the wording is not fixed.

This opt-in mode uses the fixed OmniRoute alias `openrouter/z-ai/glm-5.3-flash`. It asks the gateway to pin the OpenRouter request to Fireworks, disable fallback, deny data collection, and require zero data retention. This synthetic test trusts the configured gateway to enforce those settings: OmniRoute may omit upstream attribution, so the response is not independent proof of which upstream served it. The service does not follow redirects or override account policy. Errors return stable codes (`provider_timeout` or `provider_failed`) without the upstream response. This test does not approve client data or establish provider-side retention guarantees.
