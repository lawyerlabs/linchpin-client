# Install Linchpin with your AI agent

This guide is written for an AI coding agent building and running Linchpin for a
user on the user's own machine. Follow it in order and stop at any step that
needs the user's decision.

## Safety rules

- Use synthetic data only. Never ask for or use real client documents,
  credentials, keys or runtime databases.
- Ask the user before installing system packages, running `sudo`, or contacting
  any external service.
- Do not deploy anything. This guide builds and runs Linchpin locally only.
- Do not push, publish, or open pull requests.
- Keep credentials and generated files outside Git.

## Prerequisites

Detect each tool before installing anything:

```sh
rustc --version                                   # need 1.95 or newer
rustup target list --installed | grep wasm32-unknown-unknown
rustup component list --installed | grep -E 'rustfmt|clippy'
cc --version                                      # C toolchain for bundled SQLite
go version                                        # only for ee/services/ai-workflows (1.22+)
```

Native Sign and Share also need the Linux GUI development libraries (Wayland,
X11, xkbcommon, D-Bus). Ask the user before installing any of these.

## Build

```sh
git clone https://github.com/lawyerlabs/linchpin-client.git
cd linchpin-client
rustup target add wasm32-unknown-unknown
cargo build --locked -p linchpin-share -p linchpin-share-cli -p linchpin-sign
```

## Run

```sh
cargo run --locked -p linchpin-sign     # native Sign, local preparation only
cargo run --locked -p linchpin-share    # native Share sender
cargo run --locked -p linchpin-share-cli -- --help   # headless Share
```

For headless Share and the firm-issued enrolment code (there is no built-in
server), follow [apps/share-cli/README.md](../apps/share-cli/README.md).

## Test

```sh
cargo test --locked -p linchpin-sign -p linchpin-share-workflow
cargo check -p linchpin-share-workflow --target wasm32-unknown-unknown --locked
cargo check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked
```

## What success looks like

- The build completes without errors.
- Sign opens and prepares a synthetic PDF locally.
- Share opens; the CLI prints its command list.
- The tests pass.

## What is unavailable

- The Windows installer and firm Setup are in progress.
- Sign renders PDF pages for preview but has only a development submission
  path; firm sending needs a configured hosted service and mail. Placement is
  not yet verified as page-accurate.
- Do not run `--workspace` builds or tests: they compile the `ee/` Share
  server, which `ee/LICENSE` does not license in self-built form.
- Share has no built-in server or enrolment code. It needs a firm-issued code.
- MCP is deferred from default builds.

## Licence

Everything outside `ee/` is MIT OR Apache-2.0. Files under `ee/` are
source-available, not open source, and read-only by default; see
[ee/LICENSE](../ee/LICENSE) before using or redistributing them.
