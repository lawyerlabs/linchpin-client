# Per-module entitlements — ADR 0019 owner decisions

The owner accepted ADR 0019 on 2026-12-20, resolving all open questions. The closed module list is `sign`, `share`, `redaction`, `batch_conversion`, `mcp_gateway` and `chat`; `extraction` and `capture` are deferred. Each module uses an `LM1` receipt with `lm1-` key IDs, a strict bounded payload, an optional positive `monthly_limit`, and a five-year cap. `LP2` stays valid and grants are additive.

Rollout uses request capability negotiation on `/manage/v1/plan` and `/v1/firm/check`; services omit `modules` unless requested so shipped strict clients keep working. Counters stay owned by each service, with UTC-month accounting, idempotent reservation counting, fail-closed restore and no document counts to the authority. Shared refusal codes and admin wording are recorded in the ADR.

Nothing is implemented. ADR 0021 references were updated; no live issuance, payment, credential use or deployment is authorised.
