# Sequential Sign plan from the licensing authority (2026-12-25)

Hosted Sign (firm mode) with `licence` configured now reads the Sign plan
from the licensing authority via `POST /v1/firm/check` (deployment UUID and
the existing licence credential in the body, server-side only, never logged
or sent to a browser). Only a `paid` answer with a future `expires_at`
entitles sequential multi-recipient sends; free, expired, refused (401/403),
malformed, oversized and timed-out answers all fail closed with
`422 sequential_unavailable` before any invitation or reservation. The call
uses the `licence.rs` agent pattern (no redirects, response size limit,
5s connect/global timeout) and runs on `spawn_blocking` via the existing
`run()` path. Other configurations keep the `PlanExchange` read. After a
licence activation, the admin plan page shows the authority's Sign answer in
this mode; a failed Share activation is still shown as failed.

Tests: local stub authority covers paid, free, expired, 401/403, malformed,
oversized and timed-out answers, plus gate-level tests for paid/expired/free
and non-sequential packages, and admin-page mapping tests. ADR 0025 amended
with a dated, proposed amendment.

Assumption: `firm/check` is called with the deployment credential in the
body only (no bearer app key is configured anywhere in this app); if the
authority deployment requires an app key, that configuration must be added
before this path can succeed against a live authority.
