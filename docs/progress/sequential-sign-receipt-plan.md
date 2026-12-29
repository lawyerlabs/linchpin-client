# Sequential Sign plan from the bundle receipt (2026-12-25)

Sequential multi-recipient sends now read the Sign plan from the licensing
authority (`POST /v1/bundle/receipt`, deployment UUID and the existing licence
credential in the body, server-side only, never logged or sent to a browser).
Only an LP2 receipt with a future `expires_at` entitles the send. A rate limit
or an unavailable authority answers `503 plan_check_unavailable` and the page
says to try again. Every other refusal answers `422 sequential_unavailable`.
Both happen before any invitation or reservation. The authority allows a
burst, then a slow refill. Single and parallel sends make no authority call.
The `PlanExchange` read is removed from the send gate.

The admin plan page, for hosted Sign, shows the plan and expiry of the receipt
after a licence action, and no Sign usage or receipt form. An ordinary load
points to Check for licence. The receipt is not applied to a Sign plan service.

Tests: route tests for refusal, expiry, non-LP2, paid, temporary failure and
parallel sends; admin plan page tests; client handling of the new code. The
unit tests of the removed functions are gone with them.

ADR 0025 has a dated amendment, accepted by the operator on 2026-12-25.
