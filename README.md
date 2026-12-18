<p align="center">
  <img src="apps/firm-setup/assets/linchpin-logo.svg" alt="Linchpin" width="360">
</p>

# Linchpin

Linchpin is a set of legal tools a law firm runs on its own private server:
encrypted file sharing, PDF signing preparation, and firm sign-in and
administration.

**Status: Alpha.** Not production-ready. Learn more at
[linchpinpractice.com](https://linchpinpractice.com).

![Linchpin Sign preparing a synthetic three-page PDF: recipients on the left, the rendered page with a placed signature field in the centre, and field position controls on the right. Send is shown as not available.](apps/sign/evidence/workspace-260/dark-placement-verified.png)

*Linchpin Sign preparing a synthetic test document locally. Nothing is uploaded.*

## Status

Working today:

- **Share** — native sender, CLI, browser sender module and a separate public
  recipient viewer are implemented. Sharing needs a firm-issued enrolment code;
  there is no built-in server.
- **Sign** — local PDF preparation, rendered page preview and field placement
  (placement is not yet verified as page-accurate). Sending is available
  only with a configured hosted service and mail. Multiple sequential signers
  and completion emails are unavailable.
- **Auth and Admin** — firm sign-in and the native administration console.

In progress or deferred:

- The Windows installer and the firm Setup flow are in progress; no production
  installer exists yet.
- Native Sign has only a development submission path; firm sending connects
  to a hosted signing API that is not yet generally available.
- Share MCP is deferred from default builds.
- AI workflows are a local test fixture, not a production service.

Capabilities and limits are recorded in [PRODUCT.md](PRODUCT.md).

## Download

The Windows installer is in progress. Until it ships, the only published build
is a synthetic test pilot:

- [v0.1.0-windows-synthetic-rc1](https://github.com/lawyerlabs/linchpin-client/releases/tag/v0.1.0-windows-synthetic-rc1)
  — **test data only.** Do not use it with real client documents.
- [All releases](https://github.com/lawyerlabs/linchpin-client/releases)

## Install with your AI agent

Point your AI coding agent at this repository. It will build and run Linchpin
Share and Sign locally with synthetic data, following
[docs/agent-install.md](docs/agent-install.md).

```
Read https://github.com/lawyerlabs/linchpin-client/blob/main/docs/agent-install.md
and follow it to build and run Linchpin Share and Sign locally with synthetic
data. Ask me before installing system packages or using any credentials.
```

## Components

| Component | Path | What it is |
| --- | --- | --- |
| Linchpin Web | [deploy/linchpin-web/README.md](deploy/linchpin-web/README.md) | PWA front door, Auth session bridge, Admin licence activation, and optional browser Sign and Share. |
| Auth | [apps/auth/README.md](apps/auth/README.md) | Firm-operated sign-in, membership, sessions and product admission. The server is `services/auth/`. |
| Admin | [apps/admin/README.md](apps/admin/README.md) | Native firm administration console (`linchpin-admin`). |
| Firm Setup | [apps/firm-setup/](apps/firm-setup/) | Firm deployment setup (`linchpin-firm-setup`). |
| Sign | [apps/sign/](apps/sign/) | Native PDF signing preparation (`linchpin-sign`). Local only. |
| Share | [apps/share/README.md](apps/share/README.md) | Native sender, CLI, server, browser module and public recipient viewer. |
| AI workflows | [ee/services/ai-workflows/README.md](ee/services/ai-workflows/README.md) | A local test fixture service in Go. Not production. |

Deployment references: [firm image targets](deploy/firm/README.md) and
[Share operations](docs/operations/share.md).

## Build from source

Requirements:

- Rust 1.95 or newer, with `rustfmt`, `clippy` and the
  `wasm32-unknown-unknown` target.
- Linux GUI development libraries (Wayland, X11, xkbcommon, D-Bus).
- A C toolchain for bundled SQLite.
- Go 1.22 or newer, only for `ee/services/ai-workflows`.

Build and run the open-source apps (this does not build `ee/`):

```sh
cargo build --locked -p linchpin-sign -p linchpin-share -p linchpin-share-cli
cargo test --locked -p linchpin-sign -p linchpin-share-workflow
cargo run --locked -p linchpin-sign
cargo run --locked -p linchpin-share
```

The full workspace checks that contributors run are in
[CONTRIBUTING.md](CONTRIBUTING.md).

Maintainers may use `scripts/cargo-local.sh` for a shared build cache; see
[docs/operations/build-caches.md](docs/operations/build-caches.md).

## Licence

| Scope | Licence |
| --- | --- |
| Everything outside `ee/` | MIT OR Apache-2.0 ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)) |
| `ee/` | Source-available under [ee/LICENSE](ee/LICENSE). **Not open source.** Read-only by default; use only as ee/LICENSE sections 6-7 permit. |

`--workspace` builds and the tests of Share, Share CLI, Admin and the Share
client also compile the `ee/` Share server. [ee/LICENSE](ee/LICENSE) licenses
`ee/` modules only in official LawyerLabs releases, so do not run or
redistribute your own builds of `ee/` code. See [NOTICE](NOTICE) and
[ATTRIBUTION.md](ATTRIBUTION.md). The names "Linchpin" and "LawyerLabs" are not
licensed.

## Repository layout

- `apps/` — native apps and CLI: Sign, Share, Admin, Firm Setup, and Auth docs.
- `services/` — Auth and Linchpin Web services.
- `crates/` — shared Rust crates (Share workflow, Auth client, theme).
- `ee/` — source-available enterprise code and services (Share, AI workflows).
- `deploy/` — deployment references (Linchpin Web, firm image targets).
- `docs/` — [architecture decisions](docs/adr/linchpin/INDEX.md), specs,
  operations and engineering records ([docs/README.md](docs/README.md)).
- `linchpin/` — contracts, design records and plans/prototypes.

`docs/progress`, `linchpin/plans` and the evidence folders (`apps/sign/evidence`,
`linchpin/docs/ui-foundation/evidence`) are engineering records, not product
documentation.

## Contributing, security and conduct

- [CONTRIBUTING.md](CONTRIBUTING.md) — how to contribute. Coding agents
  contributing code follow [AGENTS.md](AGENTS.md).
- [SECURITY.md](SECURITY.md) — report vulnerabilities privately through GitHub
  private vulnerability reporting, never in a public issue.
- [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

See also [PRODUCT.md](PRODUCT.md) and [DESIGN.md](DESIGN.md).
