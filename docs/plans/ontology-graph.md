# Plan: ontology graph and matter timeline

**Note (2026-12-26):** Code from this plan is merged ([PR #90](https://github.com/lawyerlabs/linchpin-client/pull/90),
`ee/crates/graph`). It is not qualified. PR #72, named below, was closed without merge.

Status: draft for operator review. No code is written against this plan until it is approved.
Crate: `ee/crates/graph` (`linchpin-graph`). Branch: `feat/ontology-graph` (PR #72).

## 1. Intent (confirmed with the operator)

- **Outcome:** give the engine a matter folder; get a timeline of dated events. Each event shows
  who, what and which document, and links to its source message or page. The timeline is the
  first view of an entity-and-relation graph.
- **User:** the operator first, then firm staff who review. Chat uses the same graph later.
- **Inputs:** mainly email (`.eml`, `.msg`) and its attachments through `doc-convert`. Secondary:
  calendars (`.ics`), contacts (`.vcf`), spreadsheets and CSV.
- **Types:** the firm defines the core types. The engine can propose new types; a proposed type
  is not used until a firm admin approves it.
- **Dates:** header and calendar dates are exact. A relative date is resolved only from an anchor
  event the engine found. With no anchor, the engine abstains.
- **Success:** (1) `graph build ./folder` produces a graph and timeline the operator inspects;
  (2) a small annotated set is scored against the gates in §7; (3) nothing goes to a firm until
  (2) passes.
- **Constraints:** firm-hosted local models only, zero outbound calls. Clean-room: no
  `ontology-anything` code, prompts or data (rules 10, 23, 26). Every fact cites its source. A
  human reviews every fact before use; nothing is auto-accepted.
- **Out of scope:** audio, video, databases, code, chat exports, a review UI, chat integration,
  `ee/services/convert`, auto-acceptance, the CLI and the pin (PRs #71, #73).

## 2. Spec change needed first

`docs/specs/ontology-anything-evaluation.md` §2 and §4 call schema induction "a liability" and
say induced schemas must never be the source of truth. The confirmed intent allows *proposed*
types. Proposed types are consistent with §4 only if they are never used before admin approval.
Step 0 amends the spec to state this rule. That change goes in its own docs PR (AGENTS.md: spec
and architecture changes use a task branch and PR).

## 3. Boundaries

| Component | Owns | Does not own |
|---|---|---|
| `doc-convert` (linchpin-libs) | PDF, DOCX, image to Markdown plus layout facts | entities, types, dates, policy |
| `linchpin-graph` (this crate) | adapters, extraction, entity resolution, graph, timeline view | file walking policy, UI, storage service, network |
| `graph build` (dev binary in this crate) | read a folder, write output files | anything firm-facing |
| `ee/services/convert` (later) | jobs, history, review, schema management | extraction logic |

The crate stays library-first. The `graph build` binary is a thin development tool, not a product.

## 4. Data model

All IDs are stable and derived from content, so a rebuild gives the same IDs.

- **Source:** one input item. Kinds: `Email`, `Attachment`, `Calendar`, `Contact`, `Sheet`.
  Holds path, content hash and (for email) `Message-ID`, `In-Reply-To` and `References`.
- **SourceRef:** points into a source: source ID plus one of header name, page and bbox, line
  range, or sheet cell. Carries provenance (`Header`, `NativeText`, `Ocr`, `Fallback`, `Model`).
- **TypeDef:** a type with a status: `Core`, `Proposed`, `Approved` or `Rejected`. Only `Core`
  and `Approved` types appear in the graph and timeline. `Proposed` items are listed separately.
- **Core types:** `Party` (person or organisation), `Matter`, `Document`, `Event`, `Amount`,
  `Date`, `Obligation`.
- **Entity:** type, canonical name, aliases, and the mentions that support it.
- **Mention:** a span of text with its `SourceRef`. Every entity, relation and event needs at
  least one mention. No mention means no fact.
- **Relation:** subject, predicate, object, supporting mentions, confidence. Core predicates:
  `sent`, `received`, `attended`, `party_to`, `concerns`, `attached_to`, `owes`, `due_on`.
- **Event:** an entity with a `when`, participants, related documents and supporting mentions.
- **When:** `Exact(datetime, tz)`, `Day(date)`, `Range(start, end)`, or
  `Relative { offset, anchor_event }`. Resolved only when the anchor resolves.
- **Abstention:** the reason a fact was not recorded: `NotFound`, `Unparseable`, `Conflict`
  (two sources disagree; both are kept), `NoAnchor`, `UnknownType`, `BelowConfidence`.

### Worked example

An email from `alice@firm.example` on 2025-03-03 says "Signed SPA attached. Completion payment is
due 30 days after signing." It has `SPA-final.pdf` attached, which is dated 2025-03-01.

- Events: `Email sent` (Exact, header), `SPA signed` (Day 2025-03-01, attachment page 4),
  `Completion payment due` (Relative +30 days on `SPA signed`, resolves to 2025-03-31).
- Relations: Alice `sent` the email; the PDF `attached_to` the email; the obligation `due_on` the
  payment event.
- If the SPA had no signing date, the payment event becomes an abstention with reason `NoAnchor`.
  It does not appear in the timeline with a guessed date.

## 5. Pipeline

1. **Ingest:** walk the folder, detect each file type, hash it, and produce `Source`s.
2. **Adapt:** each adapter turns a source into text units and header facts with `SourceRef`s.
   Email: headers (deterministic), body (plain text preferred; HTML stripped), attachments
   as pages the caller already converted. Calendar and contacts: deterministic fields.
3. **Extract:** run the deterministic extractor first. Then the model extractor, when one is
   configured, through the `Extractor` trait. Output: mentions, candidate entities, relations,
   events and abstentions.
4. **Resolve:** merge entities. Exact email addresses merge without a model. Name variants merge
   only with supporting evidence (the same address, or a contact card). Ambiguous cases stay
   separate and are listed for review. A wrong merge is worse than a missed one.
5. **Thread:** group emails by `Message-ID` / `References` so a quoted reply does not create
   duplicate events.
6. **Date:** resolve `When` values. Relative dates resolve only from anchors; otherwise
   `NoAnchor`.
7. **Deduplicate events:** merge events with the same type, participants and resolved date.
   Keep all supporting mentions.
8. **Emit:** `graph.json` (versioned schema) and `timeline.md` plus `timeline.html`. Proposed
   types and abstentions go to a separate review section.

## 6. Steps

Each step is its own commit, with tests, fmt and clippy `-D warnings` passing.

| # | Step | Acceptance check |
|---|---|---|
| 0 | Amend the evaluation spec for proposed types (separate docs PR) | Spec states the approval rule; operator approves |
| 1 | Data model: replace the flat-field scaffold with §4 types and a `graph.json` serialiser | Round-trip test; every relation without a mention is rejected at construction |
| 2 | Email adapter: `.eml` headers, body, threading | Synthetic thread of 3 emails gives 3 sent events, correct parties, 1 thread; quoted text adds no events |
| 3 | Attachment adapter for pages the caller converted | Attachment facts cite page and bbox; pages with no bbox cite page only |
| 4 | Entity resolution (deterministic) | Same address merges; "J. Smith" without evidence stays separate and is listed |
| 5 | Dates and timeline view | Relative date with an anchor resolves; without one gives `NoAnchor`; timeline sorted, deduplicated |
| 6 | `graph build ./folder` dev binary | Operator runs it on a synthetic matter folder and inspects output (**first demo**) |
| 7 | Secondary adapters: `.ics`, `.vcf`, CSV, spreadsheets | One fixture each; facts cite line or cell |
| 8 | `.msg` adapter | Same results as the `.eml` copy of the same fixture |
| 9 | `Extractor` trait plus local-model extractor (`glimmer-multi`, loopback only) | Off by default; refuses non-loopback URLs; abstains when output has no source span |
| 10 | Type proposals | Model-proposed types land as `Proposed`; they do not appear in the graph until approved in config |
| 11 | Annotated set (about 10 synthetic threads with attachments) and scoring harness | Harness reports entity F1, relation F1, event-date accuracy, unsupported rate, abstention rate, p95 latency |
| 12 | Spike run and decision | Gates in §7 pass or fail; result recorded in the evaluation spec |

Steps 1 to 6 need no model and no operator decision. Step 9 onward needs the model choice (§8).

## 7. Gates (set before any results)

- Entity F1 ≥ 0.80 and event-date accuracy ≥ 0.90 on the annotated set.
- Unsupported facts < 1%. A fact is unsupported if its cited span does not contain it.
- p95 ≤ 5 s per email or page on the operator's minimum hardware.
- Zero outbound calls, checked with the network blocked during the run.
- A wrong entity merge counts as a failure in review even if F1 passes.

If the model extractor fails the gates, the graph stays deterministic plus human-entered facts.

## 8. Operator decisions

1. **Model:** `glimmer-multi`, served locally. Open: minimum hardware for the p95 gate.
2. **`.msg`:** required before the first firm trial (step 8 is in scope for v1).
3. **`doc-convert` pin (PRs #71, #73):** out of scope for this plan. The graph crate does not
   depend on `doc-convert`. The attachment adapter (step 3) takes already-converted pages
   (text, page index, optional bbox, provenance); the caller runs `doc-convert`.

## 9. Risks

- **Invented facts:** blocked by the mention rule and by scoring the unsupported rate.
- **Wrong merges:** resolve conservatively; list ambiguous cases for review.
- **Quoted email text:** threading and quote stripping must stop duplicate events.
- **Time zones:** store the header zone; never convert without one.
- **Client data in tests:** fixtures are synthetic only, with recorded provenance.
