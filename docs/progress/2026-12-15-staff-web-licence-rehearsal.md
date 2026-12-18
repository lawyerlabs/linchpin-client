# Staff-web annual licence rehearsal (#305)

`scripts/test-staff-web-licence.py` is a local, synthetic end-to-end rehearsal.
It starts Auth, staff-web, Sign, Share and the licensing authority against a
throwaway Postgres container, loopback TLS and stub mail. All identities,
credentials, codes, receipt keys and storage are temporary; no hosted provider,
email delivery, payment, client document or deployment is used.

The probe checks: server-created mode-600 licence credential and synthetic setup
enrolment; authenticated host/origin/admin boundaries; Free display; wrong and
credential-mismatched code refusal without code spend; activation, exact retry
and receipt fetch; authority outage messaging; renewal with Share unavailable,
then recovery by receipt fetch; staff-web restart; grant revocation; sign-out;
and a scan that service logs contain none of the generated codes, credentials,
credential digest or signing seeds.

Auth caps short-lived delegated credentials per browser session. The rehearsal
uses separate synthetic sessions for its independent browser captures and
reuses a fresh capture session for post-outage recovery. This exercises recovery
without treating that cap as an authority outage or exhausting the synthetic
email-code budget.

Optional `--evidence` runs local Chromium with external Playwright and axe-core,
writing screenshots, matching ARIA snapshots, axe output and keyboard trace
outside Git. The 2026-12-15 Linux run captured Free non-admin, Paid wide,
Paid 390px-wide, and partial-renewal states; axe reported zero WCAG 2/2.1 AA
tag violations in each. The keyboard trace reached the licence-code field from
the skip link with a solid focus outline and submitted with Enter. This is Linux
browser evidence only, not Windows or macOS evidence, human screen-reader, or
production qualification.
