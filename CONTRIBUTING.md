# Contributing

Thanks for helping with Linchpin (Sign and Share). This covers the basics. The
rules agents and maintainers follow are in [AGENTS.md](AGENTS.md); read it before
changing code.

## Branches and pull requests

- Branch per issue off `prepare/linchpin-client`: cut a branch from
  `origin/prepare/linchpin-client` and open the pull request against it. One issue,
  one branch, one pull request.
- Work moves through three tiers: `prepare/linchpin-client` (integration, where
  development happens) → `dev` (staging) → `main` (production). Do not open
  feature or fix pull requests against `dev` or `main`; they receive reviewed
  promotions from the tier below.
- One issue per pull request. Search open and closed issues and pull requests
  first; if the work is already done, say so and stop.
- Claim an issue in a comment before writing code, and say there if you stop, so
  two people don't build the same fix.
- Say in the pull request which checks you ran, and which you did not.

## Checks

Run these for the crates you changed and report the result:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo check -p linchpin-share-workflow --target wasm32-unknown-unknown --locked
cargo check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked
```

The workspace checks compile and run the `ee/` Share server in tests (Share,
Share CLI, Admin and the Share client use it as a test dependency).
[ee/LICENSE](ee/LICENSE) does not license running self-built `ee/` code. If
you have no written permission from LawyerLabs Inc., run checks only for the
crates you changed that do not depend on `ee/`, say so in the PR, and
maintainers will run the full checks.

Locally, run Cargo through `scripts/cargo-local.sh` (see the README) to share the
build cache. Do not report a check that did not run as passed.

## Data and secrets

- Use synthetic fixtures only.
- Never commit credentials, client documents, runtime databases, blobs or keys.
  Keep all runtime state outside Git.

## Licensing of contributions

- Contributions outside `ee/` are accepted under the repository licence, MIT OR
  Apache-2.0 (inbound equals outbound). See [LICENSE](LICENSE),
  [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).
- Do not submit changes under `ee/` unless LawyerLabs Inc. has agreed in writing
  (`ee/LICENSE` section 3). Files under `ee/` are not open source.
- A new dependency's licence must be compatible with this project. Check
  [ATTRIBUTION.md](ATTRIBUTION.md) and [NOTICE](NOTICE) first.
- Do not copy or read GPL, LGPL or AGPL source, or another product's code, assets
  or wording.

## Code expectations

A short summary; [AGENTS.md](AGENTS.md) is the full rule set.

- Reuse existing helpers and follow the surrounding patterns.
- Fix the code a lint reports; do not silence it with `allow`.
- Non-test code should not panic. `unsafe` is permitted only in
  `crates/linchpin-windows-store`, each block with a `// SAFETY:` comment.
- Keep secrets and personal details out of code, logs, fixtures and requests.
- UI changes should work by keyboard, keep focus visible, and meet contrast
  (text 4.5:1, controls 3:1). Colour should not be the only signal.
- Do not present unsupported, partial or placeholder behaviour as success. Say so
  in the UI, CLI and automation results.
- Every feature should also work without the GUI, through the automation
  interface.

## Progress notes

Append a new fragment under `docs/progress/` for each change rather than editing
existing fragments, so parallel work does not conflict.

## Coding agents

Follow [AGENTS.md](AGENTS.md). Do not commit your tool's own files (for example
`.claude/` or `.cursor/`).

## Security

Do not open a public issue for a vulnerability. Report it privately as described
in [SECURITY.md](SECURITY.md).
