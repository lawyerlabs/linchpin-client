# Matter timeline: first production target

**Note (2026-12-26):** PRs #90 and #91 are merged. PR #88 was closed without merge.
No quality, release or deployment qualification follows from the merge.

Status: operator direction for planning; not a release, deployment approval, or
evidence that the capabilities below exist. Reconcile the proposed structured
extraction specification in PR #91 with this record before implementation.

## Workflow and inputs

The first production target is a staff-facing matter timeline for one
controlled firm. An authorized staff member selects a matter and its sources,
reviews candidate events and their evidence, and accepts, corrects or rejects
each candidate before any authorized downstream use. MCP is a separate later
surface. Generic document extraction remains a subsequent use case.

The initial scope includes `.eml`, `.msg`, attachments, calendars, contacts,
CSV and spreadsheets. Identify and qualify the actual variants used by the
firm; unsupported, skipped, failed and partially processed input must remain
visible. Attachment contents use the existing local conversion path. Scanned
PDF and image OCR each need their own qualification.

## Data and review boundaries

The operator permits original document content to be sent to a firm-hosted
local model within approved firm infrastructure. This does not authorize cloud
inference or a production deployment. Firm authorization, matter and user
access, model endpoint and egress controls, guard policy, retention, deletion,
and audit remain to be specified and verified before processing firm data.
Redaction is not a mandatory precondition for this local-model workflow.
Nothing here amends ADR 0004, ADR 0006 or proposed ADR 0021, or expands the
permitted `rewrite-selection` or proposed redaction-service workflows; a
separate approved design is required if the implementation changes those
boundaries.

Each candidate retains its source version, location, conversion warnings,
schema version and review state. Citation validity and matching text do not
alone establish that the source supports a claim. Proposed types require firm
administrator approval before use, and type approval never replaces review of
each candidate. Changes to source, schema or candidate invalidate affected
decisions; concurrent or stale reviews must not silently approve changed data.

## Qualification target

The observed target server is x86_64 with an AMD Ryzen 5 5500 (6 cores,
12 threads), 60 GiB system RAM, and an AMD Radeon RX 7900 XTX with 24 GiB
VRAM. This identifies the initial test target, not a demonstrated minimum;
available resources, software and model versions must be recorded with runs.

Before firm use, measure entity F1 of at least 0.80, event-date accuracy of
at least 0.90, unsupported facts below 1%, p95 at most 5 seconds per email
or page including attachment work, zero outbound calls, and no wrong entity
merges. Define denominators, source verification, the independent annotations,
and the aggregation and timing procedure before the run. Record relation
metrics and input coverage as well. Synthetic results alone do not establish
real-world performance or authorize production use.

The implementation and evaluator remain under review in PR #90; PR #88 covers
graph CI selection. Independent evidence verification, detached-evaluator CI,
local extraction, complete ingestion, review and production controls, target
qualification and firm acceptance remain open.
