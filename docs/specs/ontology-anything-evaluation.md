# Tech spec: ontology-anything evaluation and structured-extraction fit

Status: **Evaluation only — no dependency adopted.** Date: 2026-12-19.
Subject: `gogoymh/ontology-anything` (Apache-2.0, Rust, 1,308 stars,
created 2026-12-06, pushed 2026-12-19).

## 1. What it is

A stateless Rust CLI / HTTP / gRPC engine that converts text, PDF, Office,
HWP, e-mail, spreadsheets, databases, code, chat exports, images, audio
and video into a schema-grounded ontology: entities and relations, each
with provenance (source file, line, timestamp). Output formats include
JSON, JSON-LD, Turtle, Neo4j, GraphML, Mermaid and MCP records.

Two properties are relevant:

- **Zero-model-call paths.** Structured inputs (ICS, VCF, code) are read
  by deterministic parsers. Unstructured text goes to an LLM, and the
  engine keeps only facts the source backs.
- **Local models supported.** `--base-url` points at Ollama, vLLM, LM
  Studio or any OpenAI-compatible server, with no API key. A hosted
  route (OpenRouter) is also built in.

Published scores (200 human-annotated documents, cache off): entity F1
0.889 (English, Re-DocRED) / 0.880 (Korean, KLUE-NER), relation F1 0.620,
0 of 2,757 facts unsupported by the source. The baseline is plain
chunk-and-merge prompting with the **same Gemini 3 Flash** (entity F1
0.711, relation F1 0.256, 10.09% unsupported facts).

## 2. Fit against Linchpin constraints

| Constraint (AGENTS.md / ADRs) | Assessment |
|---|---|
| Rule 10: git deps only from `storytold` / `lawyerlabs/linchpin-libs` | **Fail.** Third-party repo. Use would require vendoring under rules 23/26 or an RFC. |
| Rule 23: no copying another product's code | **Fail for code reuse.** Design ideas may inform Linchpin-written code; no code, prompts or benchmarks may be copied. |
| Rule 26: licence on `standards/licences.md` | Apache-2.0 — likely allowlisted, **unverified**. Must be confirmed in `storytold/craft-contrib` before any vendoring. |
| Local-only, no cloud in v1 (chat intent) | Partial. Local `--base-url` path exists, but published scores are cloud-model scores. Local extraction quality is unproven. |
| Fail-closed, no async runtime in guard | **Fail as a component.** It is a microservice (HTTP/gRPC) with its own runtime; the guard and `ee/services/` are in-process, fail-closed, synchronous. |
| Firm-admin-dictated schemas (structured extraction) | **Partial.** It can *induce* a schema from documents; firms need *dictated* schemas with human review. Induction is a liability, not an asset, here. |
| Provenance and abstention | **Good fit.** Per-fact provenance and "keeps only facts the source backs" map directly onto `layer-convertdoc`'s vocabulary (accepted occurrence, abstention). |

## 3. Where it fits (as design reference)

1. **Structured extraction (receipts, invoices).** The schema-grounded
   extraction model — firm-admin-defined schema, extract only facts the
   source backs, provenance per field, human review before fields are
   usable — is the reference design for the `ee/` extraction service.
   The two gates (scanned PDFs, then standalone images) and
   measure-then-threshold approach from the OCR work apply unchanged.
2. **Chat Q&A grounding.** A knowledge graph as agent memory / grounded
   context fits the chat surface better than raw chunk retrieval:
   answers cite extracted entities and relations with provenance.
3. **Zero-model-call deterministic parsers.** The principle that
   structured inputs (calendars, contacts, code) should be read without
   a model call is adopted for Linchpin's own extraction path.

## 4. What it does not fit

- A dependency, vendored copy, or service in the Linchpin deployment.
  Two weeks old, single author, no audit, unknown telemetry; the
  benchmark uses a cloud model. Importing it imports all of that.
- Schema induction as a source of truth. Firm schemas are dictated and
  reviewed; induced schemas must never be the source of truth for a
  matter. Proposed types are allowed under the rule in §7.
- Any path where extraction output is used without human review.

## 5. Spike plan (decision gate)

Run before any adoption decision. All inputs synthetic; all runs local.

1. **Local-model eval.** Run the engine against Ollama (firm hardware
   floor) on a synthetic corpus: 20 receipts, 20 invoices, 10 scanned
   PDFs (via the ADR 0020 OCR path). Record entity/relation F1 against
   hand-annotated truth, unsupported-fact rate, latency and memory.
2. **Pass thresholds (measure first, then set).** Initial gate: entity
   F1 ≥ 0.80, unsupported facts < 1%, p95 latency ≤ 5 s/page. If the
   gate fails, extraction stays human-only and the engine is dropped.
3. **Dictated-schema check.** Verify a firm-dictated JSON schema can be
   supplied and enforced, with abstention when a field is not backed.
4. **No telemetry check.** Confirm no outbound calls in local mode
   (network namespace / firewall log).

If the spike passes, reimplement the extraction core in
`lawyerlabs/linchpin-libs` (Linchpin-written, no copied code) and put
firm policy in `ee/`. If it fails, keep the design reference only.

## 6. Decision

- **Do not depend on or vendor `ontology-anything`.**
- **Adopt its design principles** (schema-grounded extraction,
  provenance per fact, abstention, zero-model-call structured parsing)
  as the reference for Linchpin's structured-extraction design.
- **Run the §5 spike** before any further decision.

## 7. Amendment: proposed types (operator decision, 2026-12-19)

The extraction engine is `ee/crates/graph` (`linchpin-graph`). Plan:
`docs/plans/ontology-graph.md`. It uses a mix of dictated and proposed
types:

- The firm defines the core types: party, matter, document, event,
  amount, date, obligation.
- The engine may propose a new type. A proposed type has status
  `Proposed` and is never used in the graph, the timeline, or any
  answer. It is listed for review only.
- A proposed type becomes usable only after a firm admin approves it.
  Rejected types stay rejected.
- Facts of a proposed type stay held until the type is approved. Each
  fact still needs human review before use.

The §5 spike changes accordingly. The corpus is about 10 synthetic
matter email threads with attachments, not receipts and invoices. The
model is `glimmer-multi`, served locally. The gates add event-date
accuracy ≥ 0.90. A wrong entity merge counts as a failure.
