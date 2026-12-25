# Sequential Sign plan from the bundle receipt (2026-12-25)

Hosted Sign (firm mode) with `licence` configured now reads the Sign plan
from the existing `fetch()` call (`POST /v1/bundle/receipt`, deployment UUID
and the existing licence credential in the body, server-side only, never
logged or sent to a browser). Only an LP2 receipt with a future `expires_at`
entitles sequential multi-recipient sends; 403 (no grant), 409 (moved or
revoked), 429 (rate limited), malformed, oversized and unavailable answers
all fail closed with `422 sequential_unavailable` before any invitation or
reservation. The route is rate-limited per client address and per
deployment; the numeric limits are not stated in the contract available in
this repo, so only the 429 behaviour is implemented. `POST /v1/firm/check`
is not used: it needs a bearer app key for registered services, which a
firm app must not have. Other configurations keep the `PlanExchange` read,
and single/parallel sends make no authority call. After a licence
activation, the admin plan page shows the fetched receipt's Sign
observation in this mode; a failed Share activation is still shown as failed.

Tests: pure receipt-entitlement tests (LP2/expired/non-LP2), gate-level
tests for LP2 unexpired, expired, non-LP2 and 403/409/429/unavailable, and
admin-page receipt-observation tests. ADR 0025 amended with a dated,
proposed amendment, corrected the same day to remove the app-key
assumption.

Flaky test: one integration test failed once under parallel load in the
previous run and passed on rerun, but its name was not captured. The full
integration suite was rerun on this branch (332 passed, 4 ignored) and on
`origin/dev` (332 passed, 4 ignored); the failure did not reproduce on
either, so it is not attributed to this change and no test was modified.
