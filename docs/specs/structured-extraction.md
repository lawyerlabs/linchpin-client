# Tech spec: structured extraction from firm documents

**Note (2026-12-26):** The graph code is merged ([PR #90](https://github.com/lawyerlabs/linchpin-client/pull/90)).
"Under review" below is history. The evaluation gates stay open.

Status: **Proposed; evaluation and implementation gates remain open.** The graph implementation is under review; no release or quality qualification is established by this document. The [evaluation](ontology-anything-evaluation.md) is a design reference only; do not copy its referenced product's code or adopt it as a dependency.

## Goal and scope

Extract candidate entities, fields and relations from firm documents against a firm-admin-defined schema. Each candidate must identify supporting source evidence or abstain. A human reviews candidates before downstream use. V1 runs within firm infrastructure with a firm-hosted model and no cloud inference. Structured inputs may use deterministic parsing without a model when a supported parser and mapping exist; unrecognized or ambiguous input is not silently guessed.

Scanned PDF OCR and standalone-image OCR are separate capability gates using the existing local conversion path. Extraction, OCR, redaction, chat and MCP remain independently scoped. No automatically accepted proposed type, automatic matter write, unreviewed downstream use, audio/video extraction or external service is included.

## Inputs and policy gates

An authorized staff member selects a document and an approved, versioned firm schema. A schema defines permitted entity and relation types, fields, value constraints and required source evidence; its exact serialization, publication authority and evolution rules require approval. Preserve the schema version with every candidate and review decision. Reject an unknown, invalid or unauthorized schema. As recorded in the evaluation amendment, the engine may propose additional types for administrator review; proposed or rejected types cannot be used, and their facts remain held. An approved type does not waive individual fact review.

Only supported, successfully converted content proceeds. Preserve conversion warnings, approximate OCR status, skipped pages and source references. An error, unavailable OCR model, unsupported input or omitted source content must remain visible; partial input cannot be presented as a complete extraction. Apply the firm-approved redaction and guard policy before any model call. The ADR 0004/0006 amendment for this document-level, redacted-only flow and the vault mapping design are prerequisites; existing ADRs are not amended by this spec. Retain reversible identity mappings only under the approved firm-hosted vault policy; do not place them in model input, general logs or candidate exports.

Firm and user authorization, entitlement checks, document access, storage boundaries, limits, retention and purge semantics must be specified at the service boundary before processing. A rejected or unavailable policy must cause zero model calls. Model endpoint allowlisting, egress enforcement and model provisioning need a reviewed firm-hosted design; selecting a local URL alone does not prove no outbound traffic.

## Candidate and review lifecycle

1. Record the source document/version, conversion status, schema/version and extraction run. Preserve stable references to source regions or text spans, including page and location where available; never invent a location or claim precision the converter did not provide.
2. Produce candidate values and relations only within the selected schema. Validate shape, types and references independently of model output. For each candidate, attach source evidence; absent, invalid, contradictory or insufficient evidence yields abstention or a reviewable unsupported state, not a fact. A citation or matching span alone does not prove a semantic claim is true.
3. Store candidates as pending review, separate from accepted facts. Surface the source evidence, schema field, warnings, incomplete pages and OCR approximation to the reviewer. Let authorized reviewers accept, correct or reject each candidate. Corrections retain provenance and identify the human edit; a correction without source support must not be represented as machine-verified.
4. Only an accepted, current-schema review decision makes a candidate eligible for explicitly authorized downstream use. Changes to the source, schema or candidate invalidate the prior approval for the affected data and require review again. Concurrent edits must not silently overwrite a review decision.
5. On failure or interruption, record a truthful failed or incomplete state; do not publish partial output as complete. Implement retention, deletion and audit only after their policy is approved. Logs must exclude document contents, credentials and reversible mappings.

## Quality gate and ownership

Before model-backed implementation is admitted for use, evaluate a local model on synthetic, independently annotated examples. The later evaluation amendment proposes about 10 matter email threads with attachments, locally served glimmer-multi, event-date accuracy of at least 0.90, and counting wrong entity merges as failures. The earlier evaluation proposes 20 receipts, 20 invoices and 10 scanned PDFs; reconcile corpus and acceptance thresholds before the gate. Record entity and relation precision/recall/F1, unsupported-fact rate, latency distribution, peak memory, host/model versions and coverage. The board's proposed initial gate is entity F1 ≥ 0.80, unsupported facts < 1% and p95 ≤ 5 seconds per page; these are proposed thresholds, not established performance. Define denominators, sample size limitations, relation criteria and target hardware before interpreting results. Independently verify schema enforcement, abstention and no outbound traffic. If the gate fails or evidence is insufficient, extraction remains human-only.

The later evaluation amendment identifies `ee/crates/graph` (`linchpin-graph`) as the proposed extraction engine; related graph implementation PRs are open. Firm-specific policy, review and persistence belong in `ee/`. Confirm ownership and dependency/revision requirements before implementation. Do not add an app-to-app dependency. MCP exposure is deferred until the session-admission contract and per-tool authorization are resolved.

## Acceptance

- Synthetic fixtures cover supported text and structured inputs, scanned PDFs and images as separately enabled gates, missing OCR models, incomplete conversion and unsupported formats.
- Invalid or unauthorized schemas, access failures and guard errors produce no model calls. Proposed types and their facts remain unusable until administrator approval, and facts still require individual review. A schema version is retained and changes invalidate affected reviews.
- Missing or contradictory evidence abstains; fabricated source references and out-of-schema output are rejected. Tests distinguish syntactic evidence validation from human judgment of semantic support.
- Pending and rejected candidates cannot reach consumers. Accept, correct and reject actions preserve reviewer identity and provenance; concurrent or stale reviews cannot silently approve changed candidates.
- Verify local-only processing and outbound denial under the actual deployment configuration, alongside access isolation, sensitive-data-free logs and approved retention/deletion behavior.
- Surface measured limitations and unsupported states in the staff workflow and any future automation result. No live deployment or quality qualification is implied by a synthetic test.
