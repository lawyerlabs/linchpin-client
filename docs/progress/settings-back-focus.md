# Settings directory keyboard return

The browser's Back action restores focus to the Settings directory link that
opened a section, using the directory entry's own history state. The section
still uses a full-page navigation. The focus handler checks the current document
for the marked link and preserves focus when the browser has already restored it.

A synthetic loopback run used the real Linchpin Auth and app binaries. The Firm
Setup destination `/login?next=/app/admin` kept the destination through email
code sign-in. Settings marked the active location, Skip to content focused
`main`, and Enter on the Plan and usage directory link opened the Plan section.
Back restored Settings and moved focus to the same Plan and usage link. The
grouped-directory integration test checks the marked links on the rendered page.
