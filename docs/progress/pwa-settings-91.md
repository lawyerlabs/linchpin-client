# PWA Settings #91 — admin Settings directory (corrections)

- `/app/admin` is now a directory ONLY (no inline editable forms, no downstream
  service fanout beyond the local firm-name read). Dedicated admin-gated GET
  routes hold the controls: `/app/admin/firm` (firm details) and
  `/app/admin/plan` (plan/usage + licence, via the existing `plan_page`).
  Signing keeps `/app/admin/signing`; all existing POST URLs, confirmation
  flows, and deep links are unchanged; POST responses still render `plan_page`.
- `/app/settings` renders the same admin directory for admins (shared
  `admin_directory` path, `admin_gate` preserved) instead of 303-redirecting,
  because `shell.js` fetches with `redirect: 'error'` and
  `X-Linchpin-Navigation: 1`. Staff keep the placeholder.
- Grouping: Firm and access (Firm details, People); Tools and integrations
  (Signing, Sharing, Email, External Plugins — unavailable text, no link);
  Plan and operations (Plan and usage, Audit "Not available yet", System).
  Status uses explicit `s.plan.is_some()` / `s.licence.is_some()` local config.
  `admin_nav` links Settings and the real Plan route with accurate
  `aria-current`.
- Evidence: `scripts/cargo-local.sh test -p linchpin-app --locked --test it`
  passed (200 tests, including `admin_settings_directory_groups_all_destinations`
  asserting in-group links, no forms on the landing, admin/staff gates per
  target, and `/app/settings` rendering under `x-linchpin-navigation: 1` with
  the session-tag header); `fmt --all` and
  `clippy -p linchpin-app --all-targets --locked -- -D warnings` passed.
- Browser evidence blocker: Google Chrome 157 is installed and Playwright
  browser binaries are cached, but no Playwright/CDP client is installed
  (Python/Node `playwright` both absent) and adding a dependency is out of
  scope; the app also needs a session bridge to render admin pages. Synthetic
  keyboard/focus and accessibility-tree evidence was therefore not captured.
