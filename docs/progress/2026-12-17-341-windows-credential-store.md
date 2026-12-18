# 341 — Windows credential store, synthetic pilot wiring

Date: 2026-12-17

Adds `crates/linchpin-windows-store`, the only Linchpin crate allowed `unsafe` (named in `AGENTS.md`), and wires it into Firm Setup for `windows-pilot` builds only. Nothing calls `enrol`, so real enrolment stays off.

- `enrolment/windows_store.rs`: `WindowsBackend` walks the trusted chain, opens the per-account leaf, requires the administrator-written anchor to match the leaf identity, then takes an exclusive lock for the transaction. Reads flush the leaf directory before returning a record. Saves stage under a fresh random name, flush, and publish without replacement. `diagnose()` returns a secret-free `StoreProblem` with the contract's remedy text.
- `enrolment/anchor.rs`: anchor text format and parser, unit-tested on Linux.
- `bin/linchpin-provision-credential-store.rs`: administrator console command. It never repairs an unsafe existing directory and never overwrites an existing store.
- Contract command name updated to the new binary.

## Checks

| Check | Result |
|---|---|
| `cargo fmt --all --check` | Pass |
| `cargo clippy -p linchpin-firm-setup --all-targets -- -D warnings` (Linux) | Pass |
| `cargo test -p linchpin-firm-setup` (Linux) | 136 passed |
| `cargo check -p linchpin-firm-setup --features windows-pilot --target x86_64-pc-windows-msvc --all-targets` | Pass with stub C compiler (type-check only; `ring` cannot build its C on Linux) |
| Same target, `cargo clippy ... -- -D warnings` | New code clean. Base branch has pre-existing failures in `prepare/` (four dead-code items and one too-many-arguments) that this change does not touch |

Not run: any Windows execution, the `linchpin-windows-store` tests (Windows only), or the qualification checklist in the contract.
