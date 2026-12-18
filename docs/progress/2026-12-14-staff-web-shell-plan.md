# Staff web shell and plan (#276, #277)

- Shell: home, profile, workspace switcher (`aria-current`, skip link), live-region network and update notices, unsaved-work guard (`form[data-guard]`), PNG icons, offline page.
- Service worker caches only `/app/offline` and `/app/shell.css`. Protected pages are never cached. A new worker waits until the person chooses "Update now", and the button refuses while a guarded form is dirty.
- Signed-out (401) and disconnected (503) are separate views.
- Admin: `/app/admin` reads Sign and Share plan independently; `POST /app/admin/{sign,share}/activate` activates a receipt. Origin header is checked; cookie is `SameSite=Strict`. Receipt is not echoed.
- `/app/sign` and `/app/share` are honest "not available yet" frames. Blocked on #283 and #284; non-admin use on #285.
- Verified: `cargo fmt`, `clippy -D warnings` (workspace), `cargo test -p linchpin-staff-web` (25 pass), both wasm checks. Not run: full `cargo test --workspace` (timed out at 10 min), real browser, real Auth/Sign/Share.
- Not verified: install prompt and service-worker update flow in a real browser.
