# Install Linchpin with your AI agent

Linchpin is one app: `linchpin-app` (`services/app`), a local web service
that serves the browser Sign and Share modules. This guide builds and
checks it. Running it needs Auth and a config file — see
[Run](#run) and [`deploy/app/README.md`](../deploy/app/README.md).

## Safety rules

- Use synthetic data only. Never ask for or use real client documents,
  credentials, keys, or runtime databases.
- Ask the user before installing system packages, running `sudo`, or
  contacting any external service.
- Do not deploy, push, or open pull requests. Keep credentials and
  generated files outside Git.

## Prerequisites

Detect before installing anything:

```sh
rustc --version   # need 1.95 or newer
cc --version      # C toolchain for bundled SQLite
```

## Build

```sh
git clone https://github.com/lawyerlabs/linchpin-client.git
cd linchpin-client
./scripts/cargo-local.sh check -p linchpin-app --locked
```

`cargo-local.sh` shares a build cache across worktrees and respects an
explicit `CARGO_TARGET_DIR`. Do not use `--workspace`: it compiles the
`ee/` server, which `ee/LICENSE` does not license in self-built form.

## Install on a Linux server (one command)

For a real server, use the installer — it builds Auth and `linchpin-app`,
bootstraps Auth, mints the service credential, writes both configs, installs
systemd units, and registers the `tailscale serve` mounts:

```sh
git clone https://github.com/lawyerlabs/linchpin-client.git
cd linchpin-client
bash deploy/linux/install.sh
```

Ask the user first: the script installs rustup if missing, uses `sudo`, and
contacts the SMTP relay it is configured with. It prompts for the firm
tailnet hostname, admin name/email, and mail settings (or preset them via
the environment variables documented at the top of the script). It deploys
the shell and Auth only; the Sign and Share browser modules are built
separately with `scripts/build-web-sign-module.sh` and
`scripts/build-web-share-module.sh` (they need the `wasm32-unknown-unknown`
target and `wasm-bindgen-cli` 0.2.129).

Manual setup is documented in [`deploy/app/README.md`](../deploy/app/README.md);
`linchpin-app` takes a `--config` JSON file and refuses to start without
Auth. It binds loopback only (`127.0.0.1:7000`).

## Test

```sh
./scripts/cargo-local.sh test -p linchpin-app --locked
```

## What success looks like

- `check` and `test` pass for `linchpin-app`.
- With Auth configured, `GET /health` answers on `127.0.0.1:7000`.
- After the installer: `systemctl is-active linchpin-auth linchpin-app`
  and `tailscale serve status` show the root and `/app/` mounts.

## Licence

Everything outside `ee/` is MIT OR Apache-2.0. Files under `ee/` are
source-available, not open source, and read-only by default; see
[ee/LICENSE](../ee/LICENSE) before using or redistributing them.
