<p align="center">

  <img src="apps/firm-setup/assets/linchpin-logo.svg" alt="Linchpin" width="360">

</p>

# Linchpin

Legal tools a law firm runs on its own private server: encrypted file
sharing, PDF signing, and firm sign-in and administration.
Staff use Linchpin in a browser over the firm's Tailscale network.

<p align="center">

  <img src="https://img.shields.io/badge/status-alpha-B7410E" alt="Status: alpha">

  <img src="https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0%20(outside%20ee%2F)-555" alt="Licence: MIT OR Apache-2.0 outside ee/">

  <img src="https://img.shields.io/badge/made%20with-Rust-B7410E?logo=rust&logoColor=white" alt="Made with Rust">

</p>

<p align="center">

  <a href="https://linchpinpractice.com">Website</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#install">Install</a> ·
  <a href="SECURITY.md">Security</a> ·
  <a href="#licence">Licence</a>

</p>

> [!WARNING]
> **Alpha — not production-ready.** The only download is a test pilot:
> use synthetic test data only, never real client documents. The
> installer is not code-signed yet, so Windows SmartScreen will warn
> you. Download only from this repository's
> [Releases](https://github.com/lawyerlabs/linchpin-client/releases) or
> [linchpinpractice.com](https://linchpinpractice.com).

## Why Linchpin

- **Your server, your data.** Share, sign-in, and administration run on
the firm's own server. Sign sends through a hosted signing
service once the firm configures it and mail.
- **Encrypted before it leaves the sender.** The Share server never
receives readable file contents or notes, the key in the link, or the
share password. It keeps operational records such as expiry times and
recipient IP addresses in the firm's audit log.
- **One app, in the browser.** Staff install nothing. Drafts stay
encrypted on the firm's own server.
- **Open source outside `ee/`.** Read it, audit it, build it yourself.

## Quick start

### With an AI agent

Give your agent the `SKILL.md` file from the official repository
(`lawyerlabs/linchpin-client`) — read by URL or from a checkout — and
ask it to set up Auth and the Linchpin web app on the target host:

> Read `SKILL.md` and follow it to install Linchpin on this host.
> First identify the official repository and a trusted ref, and ask
> before fetching anything. Do preflight first, show me what you
> found, and ask before installing packages, using sudo, changing
> services or Tailscale Serve, or creating persistent data.

`SKILL.md` covers source verification, preflight, all install paths,
secret handling, and truthful verification. A development branch is
not a production or released build; the skill says so and asks you to
confirm the ref before installing.

### Without an agent

- **Dedicated Linux host:** follow
[docs/agent-install.md](docs/agent-install.md), then run
`bash deploy/linux/install.sh` from a full checkout.
- **Docker on Windows, Mac or Linux:** follow
[deploy/compose/DESKTOP.md](deploy/compose/DESKTOP.md) (one guided
setup command). To use a Linux host's own Tailscale instead, follow
[deploy/compose/README.md](deploy/compose/README.md).

The systemd installer and the Compose sample both set up Auth and
the staff web app over Tailscale Serve. Re-running them is not
unconditionally safe: the systemd installer refuses some unsafe
states (a hostname differing from the installed Auth config, partial
TLS state, or a legacy credential without its config) instead of
proceeding, and the Compose setup rerun rules depend on whether
initialization completed and the installation ID was saved — see
`deploy/linux/install.sh` and `deploy/compose/README.md` before
re-running either. A repeat run can move the mail settings to one
setting that Auth and the app share. If the two have different mail
servers, the systemd installer stops; set `MAIL_SETTING` to `auth` or
`sign`.

**Warning:** An earlier version cannot read the moved mail setting. Make
a backup before you update, and do not downgrade without it.

The guided setup guide is partly untested; see its Limitations section.

## Install


| Platform        | How to get it                                                                                                                                                    | Status                                                                                                                                     |
| --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| Windows x64     | [v0.1.0-windows-synthetic-rc1](https://github.com/lawyerlabs/linchpin-client/releases/tag/v0.1.0-windows-synthetic-rc1) (`Linchpin-Windows-Synthetic-Pilot.zip`) | Test pilot: synthetic data only, unsigned                                                                                                  |
| Windows x64     | [Guided setup](deploy/compose/DESKTOP.md) in WSL                                                                                                                 | Linchpin has no Windows program ([ADR 0015](docs/adr/linchpin/0015-firm-container-stack.md#amendment-for-lawyerlabslinchpin-ops122-no-windows-program)); not tested on Windows |
| Linux (systemd) | [deploy/linux/install.sh](deploy/linux/install.sh) from a source checkout                                                                                        | Alpha; fixed layout `/opt/linchpin`, `/var/lib/linchpin`, `/etc/linchpin`                                                                  |
| Linux (Docker)  | [deploy/compose/README.md](deploy/compose/README.md)                                                                                                             | Alpha sample; build on a matching Linux host                                                                                               |
| Guided setup    | [deploy/compose/DESKTOP.md](deploy/compose/DESKTOP.md)                                                                                                           | Docker Engine on Linux or in WSL, or Docker Desktop; node enrolment, real SMTP delivery and reboot recovery untested |
| Linux           | [Build from source](#build-from-source)                                                                                                                          | For developers                                                                                                                             |


Every release is listed under
[Releases](https://github.com/lawyerlabs/linchpin-client/releases).

### Check your download

Each release includes `SHA256SUMS.txt`. On Windows, in PowerShell:

```powershell
Get-FileHash .\Linchpin-Windows-Synthetic-Pilot.zip -Algorithm SHA256
```

The hash must match the line for that file in the same release's
`SHA256SUMS.txt`. If it does not, delete the download and do not run it.

## What runs where


| Part                                             | Where it happens                                                                                                                                                                     |
| ------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Share: encrypting files and notes                | The sender's device (browser module or CLI)                                                                                                                                          |
| Share: storing encrypted shares                  | Your firm's Share server — encrypted files and notes plus operational records (expiry, token hashes, recipient IPs in audit events), never readable contents, link keys or passwords |
| Share: opening a share                           | The recipient's browser, which decrypts locally. The key travels in the link fragment, which browsers do not send to the server                                                      |
| Sign: opening, previewing, placing fields        | The staff member's browser                                                                                                                                                           |
| Sign: drafts                                     | Your firm's Linchpin browser application server, stored encrypted                                                                                                                    |
| Sign: sending for signature                      | Sends through a hosted signing service once the firm configures it and mail                                                                                                          |
| Sign-in and administration                       | Your firm's Auth service and the browser application                                                                                                                                 |


Staff access is browser-only over the firm's Tailscale network, with
sign-in. External Share recipients and Sign signers use scoped browser
links without Tailscale. The CLI and MCP are not customer access paths.

## Status

Working today:

- **Share** — browser sender module, CLI and a separate public recipient
viewer are implemented. The CLI needs a firm-issued enrolment code; there
is no built-in server.
- **Sign** — PDF preparation in the browser, rendered page preview and field
placement (placement is not yet verified as page-accurate). Sending is
available only with a configured hosted service and mail. Signing in
sequence needs a paid Sign plan. Signers get the signed PDF by email. The
sender also gets the signing certificate page and audit log, if they fit.
Live delivery is not qualified.
- **Auth and Admin** — firm sign-in, and administration pages in the
browser application.

Built, optional and not released:

- **[Capture](docs/features/capture.md)** — staff record and transcribe on
the firm's server (**Record**). The guided setup turns it on and downloads the
speech model.
- **[Draft](docs/features/draft.md)** — Ontario court documents. Needs its
own licence and an administrator's approval.
- **[External Plugins](docs/features/external-plugins.md)** — approved
services such as CanLII lookup. Needs a licence and an administrator's
approval.

In progress or deferred:

- The guided setup is the route for Linux and WSL. It is not qualified, and
no release is published.
- Share MCP is deferred from default builds.
- AI workflows are a local test fixture, not a production service.

NixOS and BSD are unsupported. The systemd installer targets a Linux
host; the Compose sample builds on a Linux host. Capabilities and
limits are recorded in [PRODUCT.md](PRODUCT.md).

## What we don't claim

Linchpin has no SOC 2, ISO 27001 or independent security audit, and it is
not qualified for production use. The test pilot and the firm Setup
evidence use synthetic data only.

## Components


| Component                    | Path                                                                     | What it is                                                                                          |
| ---------------------------- | ------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------- |
| Linchpin browser application | [deploy/app/README.md](deploy/app/README.md)                             | PWA front door, Auth session bridge, Admin licence activation, and optional browser Sign and Share. |
| Auth                         | [services/auth/README.md](services/auth/README.md)                       | Firm-operated sign-in, membership, sessions and product admission.                                  |
| Firm Setup                   | [apps/firm-setup/](apps/firm-setup/)                                     | Firm deployment setup (`linchpin-firm-setup`).                                                      |
| Share                        | [apps/share-cli/README.md](apps/share-cli/README.md)                     | CLI, server, browser module and public recipient viewer.                                            |
| AI workflows                 | [ee/services/ai-workflows/README.md](ee/services/ai-workflows/README.md) | A local test fixture service in Go. Not production.                                                 |


Deployment references: [firm image targets](deploy/firm/README.md) and
[Share operations](docs/operations/share.md).

## Build from source

Requirements:

- Rust 1.95 or newer, with `rustfmt`, `clippy` and the
`wasm32-unknown-unknown` target.
- Linux GUI development libraries (Wayland, X11, xkbcommon, D-Bus), for
Firm Setup.
- A C toolchain for bundled SQLite.
- Go, only for the Go modules. `ee/services/ai-workflows/adminui` needs Go
1.26.12. The other modules need 1.25.0 or older.

Build and test open-source parts (this does not build `ee/`):

```sh
cargo build --locked -p linchpin-share-cli
cargo test --locked -p linchpin-share-workflow
cargo run --locked -p linchpin-share-cli -- --help
```

The full workspace checks that contributors run are in
[CONTRIBUTING.md](CONTRIBUTING.md). Maintainers may use
`scripts/cargo-local.sh` for a shared build cache; see
[docs/operations/build-caches.md](docs/operations/build-caches.md).

## Security

Report vulnerabilities privately through GitHub private vulnerability
reporting — see [SECURITY.md](SECURITY.md). Never open a public issue
for a vulnerability, and never include real client data, credentials,
or keys in a report. Synthetic pilot releases are test-only.

## Licence


| Scope                    | Licence                                                                                                                                 |
| ------------------------ | --------------------------------------------------------------------------------------------------------------------------------------- |
| Everything outside `ee/` | MIT OR Apache-2.0 ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE))                                                        |
| `ee/`                    | Source-available under [ee/LICENSE](ee/LICENSE). **Not open source.** Read-only by default; use only as ee/LICENSE sections 6-7 permit. |


Contributions outside `ee/` are accepted under MIT OR Apache-2.0.
`--workspace` builds and the tests of Share, Share CLI and the
Share client also compile the `ee/` Share server; `ee/LICENSE` licenses
`ee/` modules only in official LawyerLabs releases, so do not run or
redistribute your own builds of `ee/` code. See [NOTICE](NOTICE) and
[ATTRIBUTION.md](ATTRIBUTION.md). The names "Linchpin" and "LawyerLabs"
are not licensed.

## Repository layout

- `apps/` — Firm Setup and the command-line tools.
- `services/` — Auth and Linchpin browser application services.
- `crates/` — shared Rust crates (Share workflow, Auth client, theme).
- `ee/` — source-available enterprise code and services (Share, AI workflows).
- `deploy/` — deployment references (Linchpin browser application, firm image targets, Linux installer, Compose sample).
- `docs/` — [architecture decisions](docs/adr/linchpin/INDEX.md), specs,
operations and engineering records ([docs/README.md](docs/README.md)).
- `linchpin/` — contracts, design records and plans/prototypes.

## Contributing

- [CONTRIBUTING.md](CONTRIBUTING.md) — how to contribute. Coding
agents contributing code follow [AGENTS.md](AGENTS.md).
- [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

See also [PRODUCT.md](PRODUCT.md) and [DESIGN.md](DESIGN.md).