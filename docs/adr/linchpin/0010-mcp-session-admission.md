# ADR 0010: MCP session admission for Linchpin products

**Status:** Proposed repository record of owner decisions for epic #139. The [session admission contract](../../../linchpin/contracts/shared/mcp/session-admission/README.md) is an approved draft (v1) tracked in #140. The decision logic is built (`crates/mcp-admission`). No verifier
exists, so all sessions are refused. Requires PR review before merge.

**Date:** 2026-12-13

## Context

Each Linchpin product can expose an MCP entry point to AI agents. `wordcraft-cli mcp` exists now. PdfCraft, LinchpinSign and Secure Share will add entry points later. A firm needs one way to decide whether a given agent may start a given product's MCP session. Today the only checks are automation roots and product consent. These checks limit what a session can touch. They do not decide whether a firm admits the agent at all.

If each product builds its own gate, the products will disagree on identity, failure behavior and logging. This ADR records where the shared rule lives, who implements it, and in what order products adopt it.

## Decision

1. **Scope.** This decision covers MCP session admission only: may this agent start this product's MCP entry point. It does not cover tool-list visibility, per-tool authorization, action policy (`prepare`/`allow`), credential issuance or revocation, or service-side enforcement.
2. **Contract home.** The normative contract is [`linchpin/contracts/shared/mcp/session-admission/`](../../../linchpin/contracts/shared/mcp/session-admission/README.md). It is versioned (`contract_version` 1) and carries JSON schemas for the request, decision and access event, plus shared conformance vectors in `vectors/`. A generic subset may move to storytold/craft-contrib later. That happens only after a second product adopts the contract and its semantics are stable.
3. **Shared Rust implementation.** Build a small prototype crate in this monorepo, `crates/craft-mcp-access`. Extract it to storytold/craft-libs after two products adopt the interface. Do not put admission inside `craft-mcp-server` or `wordcraft-mcp`. Do not build a central `apps/mcp` gateway.
4. **Adoption order.** WordCraft (`wordcraft-cli mcp`) adopts first. PdfCraft then proves compatibility by running the same conformance vectors against its own call. LinchpinSign and Secure Share adopt when their MCP entry points exist.
5. **Policy authority (first release).** A firm administrator sets `mcp_access` in a file the agent cannot write. A missing or unreadable file yields `unavailable`. A later release moves policy ownership to a service. That move does not change the contract version.
6. **Decision semantics.** `mcp_access` is `enabled` or `disabled`, scoped by firm × product × entry point × agent. `enabled` yields `allowed`. `disabled` yields `denied`. A missing, malformed, unknown, stale or unverifiable input yields `unavailable` (fail closed). Only an agent credential can be admitted. A `user` or `device` credential yields `denied` with reason `wrong_credential_type`. The contract README holds the full reason-code table.
7. **Signing service.** The hosted Go signing adapter stays an isolated Documenso test prototype with no MCP entry point. It is outside this epic.
8. **Enforcement position.** Admission is additive. The existing automation-root and product-consent checks run first; admission runs after them and before the protocol loop. A denied or unavailable session reads no stdin and sends no `initialize`. The CLI and MCP result must report the denial or unavailability; no placeholder success.

## Alternatives considered

- **Gate inside `craft-mcp-server` or `wordcraft-mcp`.** Rejected. It couples firm policy to a protocol library or to one product, and other products could not reuse it without the WordCraft stack.
- **Central `apps/mcp` gateway.** Rejected. It adds a new process and deployment surface, and each product would still need a local check.
- **Publish to craft-contrib and craft-libs now.** Deferred. One adopter cannot show which parts are generic. Promotion waits for a second product.
- **Per-product gates with no shared contract.** Rejected. The products would drift on identity, failure handling and logs.

## Consequences

- Every product MCP entry point gets one admission check with the same inputs, decisions and reason codes. The conformance vectors are the compatibility test.
- **Fail-closed operational risk.** An administrator mistake, or a policy file that is missing or unreadable, blocks all agent sessions for the affected scope. This is intended. Operators must diagnose it from the reported reason code and the access event.
- Access events record `timestamp`, `firm`, `product`, `entry_point`, `agent`, `decision`, `reason` and `contract_version`. They never record the credential, policy file contents, document names or document bytes.
- The prototype crate is monorepo-only until extraction. Extraction to craft-libs and any craft-contrib promotion need their own PRs and authorization.
- Rust and Go implementations consume the schemas and vectors independently. A change to decision values, reason-code meaning or required fields needs a new contract version.

## Security considerations

This decision defines part of a security boundary. Until a product service verifies the same decision, the local gate is a guardrail, not a security boundary: an agent that controls the local machine or the policy file location can bypass it. The policy file must be writable only by the firm administrator. The gate receives a credential verification result, not a raw secret. Credential format, issuance and revocation are out of scope for v1 and remain open.

## Open questions

- Credential format, verification path and revocation (outside v1).
- Policy file location and permissions per platform.
- The accepted minimum policy version that defines `policy_stale`.
- When and how the service takes over policy ownership.
