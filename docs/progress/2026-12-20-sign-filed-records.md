# Sign filed records (PR 6)

Encrypted `RecordStore` (`services/app/src/sign_records.rs`) over the draft key:
`version ‖ nonce ‖ AES-256-GCM`, AAD `"<id>/<filename>"`, `meta.bin` last.
Poller files through it; record HTTP routes added under `/app/sign/api/records`
with `sign.record.*` admission. Auth client gains the record operations and
accepts policy version 4 (the server bumped globally in PR 2).

Checks: `cargo test -p linchpin-app -p linchpin-auth-client --locked` (187 + 17
passed), clippy `-D warnings` clean on both crates, `cargo fmt` on both crates.
`cargo fmt --all --check` still reports the pre-existing unformatted
`services/auth` cherry-pick; left untouched.

Operator review required before merge (auth and crypto changes).
