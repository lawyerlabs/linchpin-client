# MCP session admission contract (v1, draft)

Status: draft. Not implemented. Tracks lawyerlabs/linchpin-dev#140 under epic #139.

## Scope

Decides whether an agent client may start one product MCP entry point.

Out of scope: tool-list visibility, per-tool authorization, action policy (`prepare`/`allow`), credential issuance and revocation, and product-service enforcement.

## Principles

1. Admission is additive. Existing automation-root checks and product consent checks still run first and still apply.
2. Admission runs before the protocol loop. A denied or unavailable session reads no stdin and sends no `initialize`.
3. Fail closed. Any value that is missing, malformed, unknown, stale, or unverifiable yields `unavailable`.
4. A local gate is a guardrail, not a security boundary, until the product service verifies the same decision.
5. Reporting is honest. Denied or unavailable must surface in the CLI and MCP result. No placeholder success.

## Request identity

| Field | Type | Meaning |
|---|---|---|
| `firm` | string | Firm identifier. Source: the policy file (see Policy authority). |
| `product` | string | One of `wordcraft`, `pdfcraft`, `linchpinsign`, `linchpinshare`. |
| `entry_point` | string | Product entry point, e.g. `mcp`. |
| `agent` | string | Agent identifier taken from the agent credential. |
| `credential_type` | string | `agent`, `user`, or `device`. Only `agent` may be admitted. |

Schema: `request.schema.json`.

## Policy values

`mcp_access` is `enabled` or `disabled`. Scope: firm × product × entry_point × agent.

| Value | Decision |
|---|---|
| `enabled` | `allowed` |
| `disabled` | `denied` |
| missing, unreadable, malformed, unknown value, stale | `unavailable` |

## Decisions and reason codes

Decision: `allowed`, `denied`, `unavailable`.

| Decision | Reason code | Cause |
|---|---|---|
| allowed | `policy_enabled` | `mcp_access` is `enabled`. |
| denied | `policy_disabled` | `mcp_access` is `disabled`. |
| denied | `wrong_credential_type` | Credential is `user` or `device`. |
| unavailable | `policy_missing` | No policy entry for the request scope. |
| unavailable | `policy_unreadable` | Policy file missing or unreadable. |
| unavailable | `policy_malformed` | Policy fails schema or parse. |
| unavailable | `policy_unknown_value` | `mcp_access` value not in the enum. |
| unavailable | `credential_unverifiable` | Agent credential cannot be verified. |
| unavailable | `policy_stale` | Policy version older than the accepted minimum. |
| unavailable | `request_malformed` | Request fails identity schema (empty required field or unknown product). |

Unknown reason codes must be treated as `unavailable` by consumers that do not recognise them.

Schema: `decision.schema.json`. Examples: `examples/`.

## Policy authority (first release)

- A firm administrator sets `mcp_access`.
- The policy lives in a file the agent cannot write.
- A missing or unreadable file yields `unavailable`.
- A service owns policy in a later release. The contract version does not change for that move.

## Credential boundary

The gate receives a verification result, not a raw secret. The agent credential is verified by the caller or the credential store. The contract only consumes `agent` / `user` / `device` and a verified flag. Credential format, issuance, and revocation are out of scope for v1.

## Access event

Fields: `timestamp`, `firm`, `product`, `entry_point`, `agent`, `decision`, `reason`, `contract_version`.

Redaction: never log the credential, policy file contents, document names, or document bytes.

Schema: `access-event.schema.json`.

## Versioning and compatibility

- `contract_version` is `1` for this draft.
- Additive optional fields do not change the version.
- Any change to decision values, reason codes meaning, or required fields requires a new version.
- Rust and Go implementations implement the schema semantics in their own types and run the conformance vectors. The JSON schemas are the normative language-neutral form; implementations need not parse them at runtime.

## Conformance vectors

`vectors/` holds synthetic cases. Each case lists input and expected decision and reason. Every adopter runs the same cases. Adoption order: WordCraft, then a PDF compatibility proof (PdfCraft runs the same vectors against its own call).
