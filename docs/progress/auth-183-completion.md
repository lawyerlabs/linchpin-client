# Auth #183 — browser pilot completion

This fragment supersedes the outstanding #183 acceptance checks recorded in
`auth-183-browser-pilot.md`. The service implementation remains at the existing
local checkpoint; this follow-up completes its HTTP and browser verification.

DeepSeek V4.1 Flash Free (`opencode/deepseek-v4.1-flash-free`, session
`ses_d8cce44b7ffeShxNhsPyGLg6I0`) wrote the HTTP regression changes. The parent
reviewed the resulting code and repaired a probabilistic test assumption:
independent code draws may collide, so the cross-transaction fixture now uses
the existing resend invariant to establish distinct values if necessary.
No authentication security parameters or allowed-origin policy changed.

The HTTP suite covers wrong/duplicate/missing Origin, mismatched pre-auth
nonce/proof, crossed transactions/code/header values, generic active/unknown/
disabled/limited responses without code disclosure, cookie security attributes,
idle and absolute session expiry, revocation and a closed mail worker refusing
before issuance. The existing queue-saturation regression remains covered.

A separate session on the same DeepSeek free model authored an ephemeral
synthetic HTTPS harness. After reviewing its sources, the parent independently
reran it: all 35 checks passed in Chrome 157.0.8103.38. Actual server JavaScript
executed, keyboard Tab/Enter completed email sign-in and sign-out, wrong-code
feedback appeared in the live region, accessibility snapshots exposed the form
labels and controls, secure/HttpOnly/Strict host cookies were present, reload
preserved session CSRF, and sign-out retained a revoked database row. No CSP or
script failures or external-host requests were observed. The sanitized report
is `auth-183-browser-proof.json`; its provenance is original synthetic project
verification, not third-party or client content. Screenshot/tree evidence and
rerun harness remain in `/tmp/linchpin-auth-browser-proof/` outside Git.

Final checks: `cargo test -p linchpin-auth-server --locked` passed 100 integration
and 3 unit tests; scoped clippy (`--all-targets --locked -- -D warnings`),
`cargo fmt --all --check` and `git diff --check` passed. The extracted workspace
has no xtask package, as recorded in the prior fragment; layers/wasm checks
remain unavailable. No workflow or unrelated application changes were made.

Limits: browser TLS used a throwaway self-signed certificate with an explicit
fixture-only certificate-error bypass, not operator certificate trust. The proof
does not establish screen-reader usability, real MTA delivery or production
readiness. No live credentials, live email, push, merge or deployment occurred.
The documented translation SHOULD departure remains. #184, #185 and #186 are
separate subsequent implementation steps.
