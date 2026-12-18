# Auth #183 — private browser pilot and review fixes

The local pilot implements browser email-code sign-in, bounded queued sendmail
submission, short-lived pre-auth state, server-side revocable sessions, stable
session CSRF and audited sign-out that retains session rows. Successful sign-in
atomically consumes the challenge, creates the session and audit record, and
queues a new-session notice. Strict new-device policy fails closed for users
who have ever registered a passkey; passkey and recovery ceremonies remain #185.
Sender identity remains operator-managed; no sender-address setting was added.

Independent read-only specification and standards reviews verified three fixes:
challenge issuance, verification outcomes and rate-limit refusals now have
transactional security audit events; notice storage failures emit a fixed,
non-sensitive diagnostic while retaining retry behavior; unexpected notice-worker
termination returns a service failure after HTTP shutdown. Regression tests cover
audit rollback, safe diagnostics and worker-triggered shutdown. Mail queue
saturation refuses admission before challenge issuance. Configuration currently
permits exactly one allowed origin equal to the server origin; no origin-policy
expansion was needed.

Verification on 2026-12-14: `cargo test -p linchpin-auth-server --locked` passed
93 integration tests and 3 unit tests; scoped clippy with `--all-targets --locked
-- -D warnings`, `cargo fmt --all --check` and `git diff --check` passed.
`cargo xtask layers` and `cargo xtask wasm` were attempted but cannot run because
this extracted workspace has no `xtask` package. No workflows changed.

The pilot deliberately departs from the translation-system SHOULD: this service
has no translation catalog or translation dependency, so the approved minimal
server pages and JavaScript use English directly. Translation integration remains
unqualified. The JavaScript and synthetic test content are original project work;
no external product assets or wording were imported. Existing notices and
attribution record the cryptographic dependencies.

This is a local implementation checkpoint, not production qualification. Actual
browser execution, synthetic HTTPS secure-cookie behavior, keyboard/accessibility
verification and the broader HTTP security matrix listed in the handoff have not
been completed. No live credentials, live mail, push, deployment or remote issue
changes were performed. Production mail remains unqualified and requires a
synchronous sendmail-compatible executable that stays within its process group.
Membership administration (#184), passkeys (#185), desktop (#186) and Sign/Share
adoption remain separate and were not started.
