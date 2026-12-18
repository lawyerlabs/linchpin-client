# ADR 0003: Share signing through one provider-neutral service per firm deployment

**Status:** Accepted by the owner; implementation and provider verification pending

**Date:** 2026-12-11

**Current scope:** [ADR 0015 decision 4](0015-firm-container-stack.md#4-sign-goes-through-a-linchpin-operated-api-relay) replaces the per-firm process topology for the firm-stack release. The provider-neutral service boundary and [ADR 0008](0008-api-only-signing-licence-boundary.md) still apply. See the [ADR index](INDEX.md).

## Context

Linchpin Docs, Linchpin Sign, and the main Linchpin app need to use the same signing capability. Documenso is the first provider, not the owner of the feature or a dependency each app should integrate separately. The [reviewed PDF handoff](../../../linchpin/contracts/README.md) already distinguishes creating an unsent signing draft from inviting recipients to sign.

## Decision

- Run **one shared Linchpin signing service per firm deployment**. Callers use a provider-neutral service contract. Keep provider credentials, provider API calls, and mapping to the intended provider workspace inside the service. Callers must not select an arbitrary provider workspace or supply a provider credential.
- Keep the Linchpin-owned service, contract, Documenso adapter, and shippable deployment configuration in private `lawyerlabs/linchpin-dev`. Run a pinned upstream Documenso image instead of vendoring or forking its server. The test instance stays in `~/stacks`; credentials and test documents stay outside product Git.
- The first operation accepts the **exact reviewed PDF** and returns a reference to an **unsent signing draft** in the intended workspace. It does not distribute the draft or send an invitation. If the provider outcome is unknown, report it as unknown and do not silently retry draft creation.
- Keep the first contract narrow. Do not expose Documenso’s full API, build a second adapter, or move signing preparation and sending into the submitting apps.

## Later scoped licence decision

[ADR 0008](0008-api-only-signing-licence-boundary.md) records the owner's acceptance of the independent API-only Community client boundary and the remaining deployment-conformance checklist. It does not resolve this ADR's separate tenancy topology or reinstate remote draft creation before the current explicit-Send boundary.

## Alternatives and consequences

- **Direct Documenso calls from each app:** fewer services, but repeats integration and spreads provider credentials and assumptions across consumers.
- **A shared client library in each app:** shares some code, but still distributes credentials and does not give Rust and Go callers one runtime boundary.
- **Chosen: shared service:** adds a service to deploy and a caller authentication boundary to define, but centralizes provider configuration and credentials. Another provider can implement the same narrow contract later. This decision does not define cross-firm hosting or production rollout.

## First milestone and handoff

Use a test caller, not a product UI. Submit one synthetic PDF through the service to the Documenso test instance. Verify the draft belongs to the intended test workspace, contains the exact submitted PDF, remains unsent, and generates no invitation. Check provider state and the test mail sink; verify the bytes with a supported retrieval method. If draft-only creation or byte verification cannot be established, report the gap rather than marking the milestone passed. Obtain authorization for the exact test workspace and credential before authenticated writes.

- [Private issue #5](https://github.com/lawyerlabs/linchpin-dev/issues/5) tracks the deployed API and credential contract. Its earlier sequencing and discovery-only scope predate this ADR; reconcile the issue before implementation. Confirm caller authentication, workspace binding, upload limits, draft references, and ambiguous outcomes before implementing the live call.
- Read-only discovery: the local instance published its v2 OpenAPI document. It lists multipart `POST /api/v2/envelope/create`, inspection through `GET /api/v2/envelope/{envelopeId}` (including `status`, `teamId`, and item IDs), original-PDF retrieval through `GET /api/v2/envelope/item/{envelopeItemId}/download?version=original`, and a separate distribution operation. The test stack configures Mailpit and its web page is reachable. These are verification candidates, not proof of draft state, workspace binding, byte preservation, or mail behavior. No credential was used and no upload was made. See [issue #35](https://github.com/lawyerlabs/linchpin-dev/issues/35) for sanitized evidence and unresolved authorization, caller-authentication, limit, and reconciliation gates.
- [Issue #34](https://github.com/lawyerlabs/linchpin-dev/issues/34) records the proposed mapping to existing issues #5–#8. The service test-caller milestone is distinct from later Word UI integration and pilot readiness. Previous Fields #15 sequencing remains unresolved; do not treat this ADR as permission to override it. The unassigned ADR 0002 number is not itself a defect.
- Review the local work for main Linchpin issues #155 (`feat/155-esign-skeleton`) and #159 (`feat/159-documenso-service`). #155’s client proves only the shape of a connectivity check in code, not draft creation. #159 contains deployment and setup work to review for reuse. Do not import either branch wholesale.

**Out of scope for this milestone:** product UI integration, a second provider, production deployment, sending invitations, and signing real documents.
