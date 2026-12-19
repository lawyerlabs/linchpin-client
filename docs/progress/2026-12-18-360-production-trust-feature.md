# Production trust feature selection

Added an opt-in `production` feature to `linchpin-firm-setup`. It enables the existing protected credential store and keeps the normal, non-pilot release verifier. `production` and `windows-pilot` are mutually exclusive at compile time. The pilot verifier and its public test root remain compiled only for `windows-pilot`; the production verifier rejects the committed synthetic pilot envelope as an unknown key.

Verification on Linux with the stable Rust toolchain:

- `cargo fmt --all --check` and `git diff --check` passed.
- `scripts/cargo-local.sh test -p linchpin-firm-setup --features production --locked`: 140 tests passed.
- `scripts/cargo-local.sh test -p linchpin-firm-setup --features windows-pilot --locked`: 141 tests passed.
- `scripts/cargo-local.sh clippy -p linchpin-firm-setup --all-targets --features production --locked -- -D warnings`: passed.
- `scripts/cargo-local.sh check -p linchpin-firm-setup --features production,windows-pilot --locked`: failed as required with `production and windows-pilot are mutually exclusive trust modes`.

This is build-time trust separation, not production qualification. The existing normal public root has not been established here as an operator-approved, custodied production root. Custody, replacement or rotation, revocation and recovery procedures, controlled signing, Authenticode signing, Windows runtime checks, and staging verification remain T05b/operator-gated work. No private key, production secret or release authorization was added.
