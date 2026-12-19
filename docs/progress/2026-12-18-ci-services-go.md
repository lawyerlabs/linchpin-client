# CI coverage for the auth service and firm Go tooling

Adds one workflow, `.github/workflows/services-and-go.yml`, so `services/auth/**` and the
`deploy/firm/backup` and `deploy/firm/release-signer` Go modules are checked. Before this, no
workflow's path filters matched any of them on `prepare/linchpin-client` or `dev`.

## What changed

- New workflow `.github/workflows/services-and-go.yml`:
  - Triggered on `push` and `pull_request` to `prepare/linchpin-client` and `dev`, filtered to
    `services/auth/**`, `crates/**`, `Cargo.lock`, `deploy/firm/backup/**`,
    `deploy/firm/release-signer/**` and the workflow file.
  - `rust-services`: `cargo fmt --all --check`; `cargo clippy -p linchpin-auth-server
    --all-targets --locked -- -D warnings`; `cargo test -p linchpin-auth-server --locked`.
  - `go`: matrix over `deploy/firm/backup` and `deploy/firm/release-signer`; `gofmt -l` failing
    on output; `go vet ./...`; `go test -race ./...`. The toolchain comes from each module's
    `go.mod` via `actions/setup-go`.
  - Conventions reuse `apps.yml` and `ai-workflows.yml`: `[self-hosted, linux, local-ci]` runner,
    `permissions: contents: read`, no secrets, the `./.github/actions/prepare-apps` composite
    action on the Rust job, the pinned `actions/checkout` and `actions/setup-go` SHAs already in
    the repository, and the same `concurrency` shape.

## Checks run

- `python3 -c "import yaml; yaml.safe_load(open('.github/workflows/services-and-go.yml'))"`: valid.
- `cargo fmt --all --check`: pass.
- `cargo clippy -p linchpin-auth-server --all-targets --locked -- -D warnings`: pass. Clippy is
  clean today, so it is gated in.
- `cargo test -p linchpin-auth-server --locked`: pass on three consecutive full runs.
- `gofmt -l` over both Go modules: no output.
- `go vet ./...` in `deploy/firm/backup` and `deploy/firm/release-signer`: pass.
- `go test -race ./...` in both modules: pass.

Not run: the `prepare-apps` composite action (it manipulates the runner-local cache and PATH and
only makes sense on the self-hosted runner). `actionlint` is not installed; the workflow was read
by eye against the existing ones.

## Remaining risks and known gaps

- One first `cargo test -p linchpin-auth-server --locked` run failed
  `tests::stopped_notice_worker_shuts_down_both_listeners` at `services/auth/src/main.rs:491`
  (`assertion failed: std::net::TcpListener::bind(address).is_ok()`). It passed alone five times
  and in three consecutive full runs after. This is a pre-existing port-reuse race in a test that
  rebinds a just-released loopback port; it is not silenced here, so the workflow may fail
  intermittently until that test is made robust.
- The path filters follow the assigned list and omit the root `Cargo.toml`. A change to workspace
  dependencies or the member list could break the auth build or the Go modules without triggering
  this workflow. `apps.yml` includes `Cargo.toml`; adding it here would close that gap.
