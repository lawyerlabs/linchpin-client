# Linchpin apps and services

Linchpin is LawyerLabs' umbrella product family: tools a firm runs on its own
deployment. Current product records cover Sign, Share and Admin; Docs and PDF
are coming-soon family members. Component availability and release
qualification vary by product.

`linchpin-apps-dev` is the private integration branch for Sign, Share, Auth,
Admin and the firm services. The staff release targets one installable PWA on a
private HTTPS origin per firm. See the [ADR index](docs/adr/linchpin-dev/INDEX.md)
for the agreed architecture and [development guide](linchpin/docs/apps-development.md)
for branch and CI scope.

The [approved Linchpin Web prototype](linchpin/plans/prototypes/current/staff-web-workspace.html)
and [workspace spec](linchpin/docs/staff-web-workspace.md) govern the PWA interface.

| Component | Current branch |
| --- | --- |
| [Linchpin Web](deploy/linchpin-web/README.md) | PWA shell, Auth session bridge, Admin licence activation, and separately configured browser Sign and Share. Browser Sign supports firm-side encrypted drafts and explicit hosted-service sending when configured; mail is required for Send. See the runbook for current limits. |
| [Auth](apps/auth/README.md) | Firm-operated service in `services/auth/` for sign-in, membership, sessions and product admission. `apps/auth/` is documentation. |
| [Admin](apps/admin/README.md) | Existing native console and checklist. Browser administration spans Auth pages and the PWA plan controls. |
| Sign | Native PDF preparation, preview and placement, with an explicit development submission path. Firm mode connects to the hosted Signing API. |
| [Share](apps/share/README.md) | Native sender, CLI, Share server, browser sender module and separate public recipient viewer. Browser encryption and recipient verification reuse `crates/share-workflow`. |
| Licensing | Clients for the hosted authority and local verification of signed metadata. |
| [AI workflows](ee/services/ai-workflows/README.md) | Separate service and development tooling governed by its own proposal. |

The [firm container stack](docs/adr/linchpin-dev/0015-firm-container-stack.md)
is the target deployment. The host-binary PWA runbook and standalone Share
deployment remain useful for qualification. Documenso stays separately
operated. WordCraft and PDFCraft source and CI are outside this branch.

## Build and check

Use Rust 1.95 or newer with `rustfmt`, `clippy` and the `wasm32-unknown-unknown`
target. Native Sign and Share require the usual Linux GUI development libraries
(Wayland, X11, xkbcommon and D-Bus); the Share service uses bundled SQLite and
needs a C toolchain.
Use Go 1.22 or newer for the signing service. No Craft font/language checkout is
needed. Native Sign and Share consume pinned external Craft UI libraries.

```sh
scripts/cargo-local.sh build --workspace --locked
scripts/cargo-local.sh fmt --all --check
scripts/cargo-local.sh clippy --workspace --all-targets --locked -- -D warnings
scripts/cargo-local.sh test --workspace --locked
scripts/cargo-local.sh check -p linchpin-share-workflow --target wasm32-unknown-unknown --locked
scripts/cargo-local.sh check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked
```

For a single product, use `-p linchpin-sign`, or both
`-p linchpin-share-workflow -p linchpin-share-server -p linchpin-share-client
-p linchpin-share-cli -p linchpin-share -p linchpin-share-viewer` instead of `--workspace`.

```sh
scripts/cargo-local.sh run --locked -p linchpin-sign
scripts/cargo-local.sh run --locked -p linchpin-share
```

The local launcher and viewer build share
`${XDG_CACHE_HOME:-$HOME/.cache}/linchpin-apps/target` across worktrees. An explicit
`CARGO_TARGET_DIR` takes precedence. Cargo locks concurrent builds and invalidates
changed source, compiler, dependency and feature artifacts normally. Bare `cargo`
still uses Cargo's configured/default target directory; the launcher does not
change your global configuration. See the [cache audit](docs/operations/build-caches.md)
for CI, local, historical and tool-download cache boundaries.

Share enrolment uses a firm-issued runtime code; there is no built-in server or
credential. See [the CLI instructions](apps/share-cli/README.md) and
[the viewer build instructions](ee/services/share/viewer/README.md). MCP remains
deferred from default builds.

Tests use synthetic data and disposable local storage. Keep all runtime state
outside Git. These build instructions do not authorize production uploads,
provider credentials, real documents, invitations or deployment.

## Development and history

See [the branch and spike handoff](linchpin/docs/apps-development.md) for the
preview agent's migration path, build commands and integration procedure.

The base is monorepo `dev` at `f01177f25`, plus the Share service originally pushed
as `d76d14b98`, through the existing `linchpinshare-dev` extraction. Sign source and
its provider service are restored unchanged from that same monorepo base; root
settings retain original dependency versions, features and applicable patches.

This branch contains **full private monorepo history**, including deleted files.
It is suitable only for a private destination unless a separate public snapshot
or history has been reviewed. Nothing here publishes a new repository or release.
The previous Share-only extraction branch is retained as a checkpoint.

Existing issue/PR references point to `lawyerlabs/linchpin-dev`. Cross-product
ADRs/specifications remain historical architecture context; they do not reintroduce
Word/PDF sources or require their build gates. This root manifest and AGENTS.md
provide the current development layout and checks.

See [AGENTS.md](AGENTS.md), [PRODUCT.md](PRODUCT.md), [DESIGN.md](DESIGN.md),
[ATTRIBUTION.md](ATTRIBUTION.md), [NOTICE](NOTICE),
[LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).

Share deployment: [operations runbook](docs/operations/share.md) and
[isolated HTTPS rehearsal](scripts/test-share-deployment.py).
