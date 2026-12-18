# Share PWA publish journey (#279)

- `/app/share` loads a Rust WASM module (`services/staff-web/share-module`) that encrypts in the page with `share-workflow`; keys, passwords and plaintext never leave the browser (ADR 0014 amendment 1).
- `staff-web` proxies create, part and commit to Share's staff listener (#284) under `/app/share/api/`, exchanging the session for a `linchpin:share:staff` token per request. Origin is required; the token never reaches the browser.
- Retry reuses the share id and idempotency key, so a lost response never creates a second share. Allowance refusal says nothing was published.
- Verified with stubs: 39 staff-web tests, 8 module tests. Not verified: a real browser, a live Auth or Share.
