# ADR 0008: Keep LinchpinSign an independent API-only Community client

**Status:** Accepted by the owner as a scoped architecture/licence-boundary decision; actual deployment verification remains open in [#126](https://github.com/lawyerlabs/linchpin-dev/issues/126). This records the owner's decision, not independent legal advice or a production clearance.

**Date:** 2026-12-12

## Context

LinchpinSign is a standalone sender app with its own preparation UI. It loads a PDF locally, places and assigns fields, and uploads only after explicit Send. A Linchpin-owned service holds provider credentials and calls Documenso. The product direction is Linchpin-operated hosting, not requiring firms to operate Documenso.

[#115](https://github.com/lawyerlabs/linchpin-dev/issues/115) combined two questions: whether an independent proprietary API client needs a commercial licence merely for API use, and whether the specific hosted image/features/deliverables comply with their applicable terms. The owner accepted the API-only boundary and requested a written ADR and closure of that broad issue. These questions must no longer be represented as one unresolved architecture gate.

## Primary evidence

The [tagged v2.22.0 licence FAQ](https://github.com/documenso/documenso/blob/v2.22.0/apps/docs/content/docs/policies/licenses.mdx) asks whether API use requires a commercial licence and says:

> No. Calling the Documenso API from your application does not create a derivative work. Your application remains under your chosen license. However, if you modify Documenso itself and provide network access, AGPL-3.0 requirements apply.

The same FAQ permits commercial Community use subject to licence compliance, and states that configuration changes and API use are not modifications. This is direct evidence of the vendor's published position on the API-client boundary; it does not waive other applicable terms.

Other controlling or relevant sources are the tagged [root AGPL](https://github.com/documenso/documenso/blob/v2.22.0/LICENSE), [commercial component terms](https://github.com/documenso/documenso/blob/v2.22.0/packages/ee/LICENSE), and [edition/feature documentation](https://github.com/documenso/documenso/blob/v2.22.0/apps/docs/content/docs/policies/enterprise-edition.mdx). Applicable licence texts and actual agreements govern; the FAQ is not a commercial feature, OEM or redistribution grant.

## Decision

1. Treat the independent **API-only Community integration as an accepted product architecture**. Do not require a commercial licence merely because the Linchpin app calls the documented Documenso API, and do not represent this API-client/derivative-work question as still blocking implementation.
2. Linchpin implements its own UI and service/adapter. Use documented Community endpoints; provider credentials and team/workspace mapping remain server-side. Do not incorporate Documenso server libraries or implementation, use its embedded editor, couple through shared database/private hooks, patch its server or unlock paid features under this decision.
3. Keep Documenso a separately deployed pinned service. This decision does not authorize supplying its binaries through an installer, mirror, VM, backup bundle or offline distribution. Hosting and server conveyance are different; browser assets still need their applicable notices and licence treatment.
4. Keep required notices and use only permitted signer-facing, branding and email capabilities. Owning the sender UI does not establish a right to every provider feature. Unknown entitlement-sensitive behavior must be resolved or omitted, not reported as supported.
5. Replace the broad #115 gate with the bounded [deployment-conformance checklist #126](https://github.com/lawyerlabs/linchpin-dev/issues/126). It verifies the actual candidate digest, enabled/executed capabilities, delivered payloads/notices, relevant agreements and provider behavior before customer use. This is not a demand to reopen the settled API-only choice.
6. Preserve product safety independently: no upload before Send, caller/sender/firm authorization, exact snapshot binding, allowance enforcement once its hosted scope is decided, durable uncertainty and verified delivery of the signed PDF plus audit record. A licence-boundary decision proves none of these implementation results.

## Observations and limits

The earlier read-only inspection matched the test image to `sha256:f9976d2142d34ee89506e161b0a5ec859a0c327f3fe0a398b46d3941fc8dd35e`, associated with v2.22.0. EE files were observed. The inspected adapter exposed no direct paid-feature calls, but absence of EE execution was not established. Presence alone is not proof of prohibited use; an absent key or API-only adapter is not proof that every server path is permitted. No independent reviewer supplied licence clearance.

This ADR does not certify an SBOM, third-party/client-side artefacts, current production configuration, multi-firm isolation, commercial feature entitlement, source/notice delivery or customer-contract compliance. Those applicable checks stay visible in #126. It authorizes no credential use, live upload/invitation, production deployment, purchase, vendor contact or publication of private material.

## Alternatives

- **Keep the whole API architecture unresolved:** rejected because the versioned vendor FAQ directly addresses API clients and the owner has accepted this boundary. It conflates a settled integration choice with release evidence still to collect.
- **Declare any HTTP-based use fully cleared:** rejected. API transport does not remove the licences of the hosted server, commercial features, browser assets or supplied artifacts.
- **Embed or fork the provider UI/server or obtain a commercial arrangement now:** not needed for the accepted API-only scope. Any future need for those capabilities requires its own decision and entitlement/compliance review before implementation or purchase.

## Consequences and reconsideration

LinchpinSign implementation may proceed within this API-only scope without a speculative requirement to open-source the independent Linchpin client or buy a licence solely for API calls. Release work must qualify the actual deployed service under #126; no blanket production approval is inferred.

Revisit this ADR for server patches, linked/embedded provider code, paid features, redistributed binaries, changed provider/hosted-service terms, or a materially different deployment/feature set. Qualify version upgrades against their actual terms and capabilities. Exact hosted tenancy topology, quota scope and retention timing remain separate decisions.

## Relationship to earlier records

[ADR 0003](0003-shared-signing-service.md) established the provider-neutral service boundary and an earlier per-firm/draft milestone. This ADR settles only the API/licence boundary; it does not silently ratify a specific shared multi-tenant topology or restore provider-draft-before-Send behavior. The current journey remains [#117](https://github.com/lawyerlabs/linchpin-dev/issues/117) and the [approved Sign baseline](../../../linchpin/plans/workspace/linchpin-sign-user-journey-design.md). #115 is superseded by this scoped decision plus #126, not closed as proof that its original deployment checklist passed.
