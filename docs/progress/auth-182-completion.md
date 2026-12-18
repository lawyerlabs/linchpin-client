# Auth #182 — local foundation completion

The private auth service now validates canonical HTTPS origins and public-suffix RP IDs before binding, requires owner-only durable state, migrates the audit schema to record high-severity emergency public-bind overrides, and refuses all browser routes until #183. Local bootstrap creates the sole firm and first administrator atomically; test coverage exercises CLI startup and refusal with synthetic identities. The service remains a pilot, not deployable staff authentication.

Checks in the auth worktree: `cargo fmt --all --check`, `cargo clippy -p linchpin-auth-server --all-targets --locked -- -D warnings`, `cargo test -p linchpin-auth-server --locked` (45 integration tests passed). No live credentials, remote changes, or deployment. The full workspace and platform checks remain outside this focused verification; #183–#185 and desktop #186 remain separate.
