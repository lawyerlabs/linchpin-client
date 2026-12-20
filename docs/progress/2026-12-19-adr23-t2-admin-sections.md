# ADR 0023 T2 — web admin sections

Added GET pages under `/app/admin` for signing, sharing, email, audit, and
system, all gated by the existing `admin_gate` (admin 200, staff 403, no
session 401). The existing `Admin sections` navigation in the plan page was
extended to all sections instead of adding a second navigation system.
Signing reuses `sign_section_html` with only destination/invite reads;
System reuses TLS, security and firm-identifier sections with only TLS/firm
reads; Sharing links to existing People/Share management and reports
not-configured when `share_management` is absent. Email reports only the
local Sign mail configuration and says delivery is not confirmed; Audit
says only that records are not shown or available on the page yet.
No new `AppState` fields, dependencies, or translation framework were added;
user-facing text remains hardcoded English, matching the current app.

Limits: no delivery, audit-record, Tailscale coordination, or certificate
renewal confirmation is claimed on these pages. Accessibility was checked by
inspecting rendered HTML for labelled nav/sections and native links; no
accessibility-tree harness exists for this crate, so a manual keyboard pass
remains. The native synthetic Share loopback fixture was not ported.
