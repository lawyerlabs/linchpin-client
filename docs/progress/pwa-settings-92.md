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

Ephemeral harness in `/mnt/seagate/romeshh/tmp/opencode/pwa91-browser/`
(`browser92.mjs`, stdout in `browser92.log`): pre-installed Playwright +
Chrome 157, synthetic HTTPS Auth stub accepting one fake session, generated
CA/config, loopback TLS proxy. Scope limit: the stub implements only the
delegate endpoint, so it cannot emulate the real Auth login flow — the
`next=/app/admin` destination itself is proven by the unit test above, not
by a browser login. Verified in the browser (2026-12-22):

- Anonymous `GET /app/admin` → 401 (readiness-probe behaviour).
- Authenticated (fake session) `/app/admin` rendered the directory with
  exactly one `aria-current` on `/app/admin`.
- Focus sequence: Tab → "Skip to content", Enter → focus `#main`.
- Focusing the "Get started" link (href `/app/admin/onboarding`) and
  pressing Enter navigated to `/app/admin/onboarding`, h1 "Get started
  with Linchpin", with all seven checklist entries, each "Not verified":
  People & access, Signing setup, Secure sharing, Email delivery,
  Activity & audit, System & backups, Plan & usage.
