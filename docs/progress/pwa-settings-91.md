# PWA Settings #91 — admin Settings directory (corrections)

- `/app/admin` is a directory ONLY (no inline editable forms, no downstream
  service fanout beyond the local firm-name read). Dedicated admin-gated GET
  routes hold the controls: `/app/admin/firm` (firm details) and
  `/app/admin/plan` (plan/usage + licence, via the existing `plan_page`).
  Signing keeps `/app/admin/signing`; all existing POST URLs and confirmation
  flows are unchanged; only licence and activation POST responses render `plan_page`.
  Confirm Cancel links return to their owning section (`/app/admin/firm` for
  firm name, `/app/admin/signing` for invitation/reset).
- `/app/settings` renders the same admin directory for admins through a shared
  render after a single `gate` exchange (verified `is_admin`); `/app/admin`
  still uses `admin_gate`. No 303 redirect, because `shell.js` fetches with
  `redirect: 'error'` and `X-Linchpin-Navigation: 1`. Staff keep the
  placeholder. Exactly one `aria-current` is marked per render, for the actual
  URL (rail Settings on `/app/settings`, admin-nav Settings on `/app/admin`).
- Grouping: Firm and access (Firm details, People); Tools and integrations
  (Signing, Sharing, Email, External Plugins — unavailable text, no link);
  Plan and operations (Plan and usage, Audit "Not available yet", System).
  Directory status uses explicit local config only (`s.plan.is_some()`, Sign,
  Share-management, firm mail, firm name); no licence status is shown on the
  directory — licence state lives on `/app/admin/plan`.
- Known existing limitation (not changed here): `shell.js` SPA navigation
  only handles `/app/`, `/app/share`, `/app/sign`, `/app/admin`,
  `/app/settings`, `/app/profile`; other admin section routes fall back to a
  full page load. The new section routes behave the same way.
- Evidence: `scripts/cargo-local.sh test -p linchpin-app --locked --test it`
  passed (201 tests, including the grouped-directory test asserting in-group
  links, no forms on the landing, explicit admin/staff statuses per target,
  single-exchange regression, and owning-section Cancel links); `fmt --all`
  and `clippy -p linchpin-app --all-targets --locked -- -D warnings` passed.
- Browser evidence: see the browser-proof section added after this commit.

## Browser proof (synthetic, loopback only)

Harness (ephemeral, under `/mnt/seagate/romeshh/tmp/opencode/pwa91-browser/`,
no repo files, no real Auth/user data, no `.env`): a Node script using the
pre-installed Playwright (`/home/romeshh/stacks/hermes-workspace/node_modules`)
and `/usr/bin/google-chrome` 157, plus a synthetic HTTPS Auth stub that only
accepts one fake 64-hex session token/audience and rejects everything else.
`linchpin-app` ran with a generated config (loopback listen, synthetic CA,
`lpa_synthetic91` installation id) behind a loopback TLS proxy so the
`__Host-` cookie could be set. Steps/results (2026-12-22):

- `/app/settings` rendered (not redirected): title "Settings — Linchpin",
  h1 "Settings", groups Get started / Firm and access / Tools and
  integrations / Plan and operations; no `<form` on the landing.
- Keyboard: first Tab focused "Skip to content"; Enter moved focus to `#main`;
  exactly one `aria-current`, on `/app/settings`. (The recorded Tab sequence
  after that was not asserted as evidence.)
- Focusing the "Plan and usage" link and pressing Enter navigated to
  `/app/admin/plan` with h1 "Plan and usage".
- Accessibility snapshot (`settings.aria.txt`, 3951 chars / 3953 bytes) shows the
  "Linchpin apps" navigation, `main`, and grouped headings/links.
