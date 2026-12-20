# Tech spec: MCP session admission

Status: **Proposed; not implemented.** This spec does not amend ADR 0010 or freeze the draft contract. Review and resolve the gates below before implementation.

## Goal and boundaries

Decide whether a verified agent may start a particular product's MCP entry point under firm policy. Product entry points remain independent; there is no central MCP gateway. Admission is additive to automation roots and product consent. It is not per-tool authorization, action approval, credential issuance or revocation, or service-side enforcement. Until a product service enforces the same decision, the local check is a guardrail, not a security boundary.

The [v1 contract](../../linchpin/contracts/shared/mcp/session-admission/README.md), schemas and vectors govern identity, decisions, reason codes and events. [ADR 0010](../adr/linchpin/0010-mcp-session-admission.md) is proposed and records a historical monorepo adoption order. The current Linchpin board proposes Share first; that differs from the ADR's WordCraft-first sequence and shared-crate destination. Resolve ownership, adoption order and library home under the current repository rules before coding; this spec does not silently override either record.

## Startup and decision

1. Require both automation roots and enforce existing product consent before admission. Refuse entry when either fails.
2. Obtain a credential verification result from an independently specified verifier. The admission logic receives the verified identity and credential type, not a raw credential. Do not infer verification from an agent-supplied identifier.
3. Read administrator-controlled policy and construct the contract request scoped to firm, product, entry point and agent. The agent must not be able to modify the authoritative policy; policy paths and permissions require platform-specific design.
4. Evaluate using the contract semantics. Only `allowed` starts the MCP protocol loop. A disabled policy or verified user/device credential is denied. Missing, unreadable, malformed, stale or unknown policy, unknown product or unverifiable credential is unavailable. Use the contract reason codes; unknown results fail closed.
5. Emit the contract access event and report denied/unavailable truthfully in the CLI. On either outcome, read no protocol stdin and send no MCP initialization response. Do not describe a CLI error before the protocol starts as an MCP response.

The contract currently lists only WordCraft, PDFCraft, Sign and Share product identifiers. Convert, Capture, chat and extraction need an approved contract change before admission can identify them. Events contain only the contract fields and must not contain credentials, policy contents, document names or bytes. Event sink, failure handling, retention and access controls are unresolved; no claim of durable auditing until specified and tested.

## Components and deployment

Each product owns its entry point and invokes a shared decision implementation. Product adapters perform root and consent checks, call the verifier and policy authority, report outcomes and start their own protocol loop only on allow. Keep product-specific authorization in its owning service. The shared decision layer consumes typed, already-verified inputs and implements the versioned contract; it must not expand automation roots or depend on another app's crate.

The first policy authority is a firm-admin-controlled file, as in ADR 0010. Missing or unreadable policy is unavailable. A later service authority requires a separate design; do not represent local policy file permissions as protection against an agent controlling the host.

## Gates and acceptance

- Resolve contract freeze, supported identities, credential verifier and trust roots, revocation behavior, policy file locations and permissions, minimum policy version, event persistence/failure behavior, library ownership and adoption order before implementing the relevant path.
- Run the shared synthetic conformance vectors unchanged for every adopter, plus cases for unreadable or malformed policy, unknown values and versions, unverified credentials and wrong credential type.
- Exercise actual process startup: missing roots or consent, denial and unavailable inputs must not read protocol stdin or start the loop; a valid allowed identity and scope must start it. Verify root containment independently for file operations.
- Verify event fields and absence of secrets, policy contents, document names and document bytes. Test event-sink failure according to the approved policy; do not invent its behavior in implementation.
- Test an agent unable to write the policy in each supported deployment configuration. Document that host-owner bypass remains possible until service-side enforcement exists.

No MCP tool is released merely because admission works; each tool still requires product-specific authorization, supported behavior and separate review.
