# PWA Settings #92 — firm-setup handoff lands on Settings

- `apps/firm-setup/src/prepare/staff_pilot.rs`: extracted pure
  `onboarding_url(hostname)` helper generating
  `https://<hostname>/login?next=/app/admin` (Settings directory, which
  links onward to the Get started checklist), replacing the previous
  `next=/app/admin/onboarding`. Sole caller is the pilot button in
  `apps/firm-setup/src/bin/linchpin-bootstrap.rs:520` (label unchanged).
  The admin readiness probe moved from `/app/admin/onboarding` (401) to
  `/app/admin` (401), collected in `READINESS_PROBES` alongside
  `("/login", 200)`. No `services/auth` logic touched; normal staff
  sign-in untouched. The seven checklist entries and their "Not verified"
  status are unchanged (`ONBOARDING_SECTIONS` in `services/app/src/router.rs`).
- Tests: two unit tests in `staff_pilot.rs` — generated handoff URL is
  exactly `https://firm.example.ts.net/login?next=/app/admin` with no
  "onboarding", and `READINESS_PROBES` covers login 200 + admin directory 401.
- Checks (isolated `CARGO_TARGET_DIR=/mnt/seagate/romeshh/tmp/opencode/pwa-settings-verification`):
  `scripts/cargo-local.sh test -p linchpin-firm-setup --locked` — 227 passed;
  `fmt --all` clean; `clippy -p linchpin-firm-setup --all-targets --locked -- -D warnings` clean.

## Synthetic browser proof (loopback only)

Method: built the reviewed HEAD (`ea06a3f`) in the isolated target dir with
`CARGO_TARGET_DIR=/mnt/seagate/romeshh/tmp/opencode/pwa-settings-verification
scripts/cargo-local.sh build -p linchpin-app --locked`, then pointed the
ephemeral harness (`/mnt/seagate/romeshh/tmp/opencode/pwa91-browser/browser92.mjs`)
directly at that binary:
`/mnt/seagate/romeshh/tmp/opencode/pwa-settings-verification/debug/linchpin-app`
(built 2026-12-22, 47,614,472 bytes). The harness uses pre-installed
Playwright + `/usr/bin/google-chrome` 157, a synthetic HTTPS Auth stub
accepting one fake session (delegate endpoint only), a generated CA/config,
and a loopback TLS proxy. Full stdout persisted in `browser92.log`;
accessibility snapshots persisted as `admin.aria.txt` (3953 bytes) and
`onboarding.aria.txt` (2542 bytes). Results (2026-12-22, exit 0):

- Anonymous `GET /app/admin` → 401.
- Authenticated (fake session) `/app/admin`: h1 "Settings", no `<form>`
  elements, group headings Get started / Firm and access / Tools and
  integrations / Plan and operations, exactly one `aria-current` on
  `/app/admin`; snapshot shows "Linchpin apps" navigation, `main`, and
  "Admin sections" navigation.
- Keyboard: Tab → "Skip to content", Enter → focus `#main`.
- Focusing the "Get started" link (href `/app/admin/onboarding`) and
  pressing Enter navigated to `/app/admin/onboarding`, h1 "Get started
  with Linchpin", with all seven checklist entries, each "Not verified":
  People & access, Signing setup, Secure sharing, Email delivery,
  Activity & audit, System & backups, Plan & usage.

Still unverified: the real Auth login flow. The stub implements only the
delegate endpoint, so it cannot emulate login; the `next=/app/admin`
destination is proven by the `onboarding_url` unit test, not by a browser
login. Advisory (not edited here): stale plans/ADR still describe the old
first-admin URL — `docs/adr/linchpin/0023-single-admin-console.md:32,111`
and `docs/plans/single-admin-console.md:23,129` reference
`/app/admin/onboarding` as the handoff destination.
