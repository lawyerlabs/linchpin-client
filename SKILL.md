---
name: linchpin-install
description: Help a user install Linchpin (firm Auth and the Linchpin web app) on a Linux host, via the systemd installer in deploy/linux/install.sh, the Docker Compose sample in deploy/compose/, or the Docker Desktop guide in deploy/compose/DESKTOP.md, including preflight, Tailscale Serve, mail setup, and truthful verification. Use when the user asks to install, set up, deploy, or troubleshoot a Linchpin server, Auth, or the staff web app; not for building Linchpin from source alone.
---
# Install Linchpin

Help a user install Linchpin: firm Auth and the Linchpin web app, for
staff browser access over the firm's Tailscale network. Base every
claim on files you have actually read in the source you are using.
Do not claim a release, package, URL, or capability that is not in a
file you have read.

Linchpin is Alpha and not production-ready. Use synthetic test data
only, never real client documents. No SOC 2, ISO 27001, or independent
security audit is claimed. A development branch is not a production or
released build: do not present any branch checkout as a release.

## Ground rules

- **Ask before acting.** Get explicit approval before installing
packages, running `sudo`, starting or restarting services, changing
Tailscale Serve or Funnel mounts, opening network listeners,
creating persistent data, or overwriting any existing configuration.
- **Preserve existing data.** Detect an existing Linchpin install
first. Never delete or replace Auth state, config, TLS material, or
stack directories without a confirmed backup and explicit approval.
- **Protect secrets.** Keep SMTP passwords, sign-in codes, CA keys,
credentials, and `.env` contents out of chat, Git, and logs. Use
mode-0600 password files; never print secret contents.
- **Say what is unverified.** If a check has not run, a route has not
responded, or browser sign-in is still pending, report it as pending
— never as done.

## 0. Get a trusted source (read-only first)

This skill may be read by URL on a machine with no checkout. Work
read-only until the user approves fetching anything.

1. Identify the official repository:
 `https://github.com/lawyerlabs/linchpin-client.git`. Do not use a
 fork, mirror, or look-alike URL unless the user explicitly confirms
 it and understands it is not the official source.
2. Prefer a checkout the user already has. Verify it read-only:
 `git remote -v` (the fetch URL must be the official repository
 above), `git rev-parse HEAD`, and `git status --porcelain`. Record
 the commit and show it to the user. A dirty or unknown checkout is
 not a trusted base for an install.
3. If there is no usable checkout, ask before fetching. On approval,
 clone into a fresh, empty directory the user names, at a ref the
 user confirms — a release tag when one is intended, otherwise a
 specific branch or commit. Record the exact ref and commit used.
 Cloning or fetching is the only network action in this section;
 install, build, and service steps still need their own approval.
4. Read the guides in that checkout (`docs/agent-install.md`,
 `deploy/linux/install.sh`, `deploy/compose/README.md`, or
 `deploy/compose/DESKTOP.md`) before quoting any command from them.

Completion: the user has seen the official-repo check, the ref and
commit to be used, and the guides that will be followed, and has
approved any fetch.

## 1. Preflight (read-only first)

1. Confirm the intended host and the chosen path: **systemd**
 (`deploy/linux/install.sh`) for a dedicated Linux host, **Compose**
 (`deploy/compose/README.md`) for Docker built on a Linux host, or
 **Docker Desktop** (`deploy/compose/DESKTOP.md`) where the guide
 applies — see the platform limits below.
2. Check prerequisites read-only: Git, Bash, `curl`, OpenSSL, Python
 3, `flock`, a C compiler/linker, Rust 1.95+ (the systemd installer
 may install rustup if Cargo is missing — approval required),
 `sudo`/`systemctl` for systemd, Docker Compose for Compose. The
 systemd installer requires `git openssl python3 sudo curl cc flock  systemctl` (plus `tailscale` unless `SKIP_SERVE=1`).
3. Check Tailscale: `tailscale status --json` for the DNS name;
 confirm HTTPS and Serve availability; review `tailscale serve  status` before touching the root or `/app/` mounts. If another
 service owns a mount, stop and resolve with the operator.
4. Check for an existing install: systemd ports 7000, 8080, 8443; for
 Compose, pick two free loopback ports and a fresh, uniquely named
 stack directory. Record existing Auth state/config locations.
5. Gather confirmed inputs: first admin display name and email (they
 need inbox access for sign-in codes), Tailscale hostname, and mail:
 reuse an existing Auth mail config or a known working
 sendmail-compatible command (`SENDMAIL`, absolute path), otherwise
 SMTP submission host and sender (default port 587, STARTTLS;
 `SMTP_USER` + `SMTP_PASS_FILE` only if authentication is required —
 operator provisions the private file, agent handles only its
 absolute path).
 If mail is not ready, a Compose install can run with email off and
 the first admin signs in with a one-time link; see "Sign in the first
 administrator" in deploy/compose/README.md. The admin or operator runs
 `docker compose run --rm admin-link` in their own terminal. Never run it
 yourself: its output is a credential.

Completion: operator has seen the host, ref, chosen path,
existing-install findings, and every input that will be used, and has
approved proceeding.

## 2. Install (only after approval)

### systemd path (Linux host)

From the checkout, as the operator's normal user with sudo access:

```sh
bash deploy/linux/install.sh
```

Preset confirmed inputs as environment variables per the header of
`deploy/linux/install.sh` (`FIRM_HOST`, `ADMIN_NAME`, `ADMIN_EMAIL`,
`SMTP_HOST`/`SMTP_PORT`/`SMTP_FROM`/`SMTP_USER`/`SMTP_PASS_FILE`, or
`SENDMAIL`; `SKIP_SERVE=1` only if the operator authorized local setup
only). The script prompts for missing fresh-install settings. It uses
the fixed layout `PREFIX=/opt/linchpin`, `DATA=/var/lib/linchpin`,
`CONF=/etc/linchpin` and rejects non-default overrides before making
any change. Its header states that existing configs and Auth state are
preserved on repeat runs, but it refuses some unsafe states instead of
proceeding — a hostname differing from the installed Auth config,
partial or unreadable TLS state, and a legacy credential without its
config — so a re-run is not guaranteed to complete; check the script's
output and the guards before assuming success. A repeat run can also
move the mail settings to one setting that Auth and the app share; if
the two differ, the installer stops until `MAIL_SETTING` is `auth` or
`sign`. Ask the operator which one. **Warning:** an earlier version
cannot read the moved setting, so do not downgrade without a backup made
before the update. It builds Auth and the
app, installs binaries/config, enables two systemd services, and
configures Tailscale Serve mounts. It does not deploy browser
Sign/Share Wasm modules unless their build artifacts are present.

### Compose path (Docker, Linux build host)

Follow `deploy/compose/README.md` step by step: build on a Linux host
matching the target architecture, stage a fresh stack directory
outside Git, create the mode-0600 `.env`, provision the local TLS CA
and Auth certificate, write `auth-config/auth.json`, run the one-time
`setup` profile once with the confirmed admin name/email, then start
with normal Compose startup. A completed setup can be rerun without
admin inputs; if initialization committed but the installation ID was
lost, rerun with the same first admin name and email. For a
replacement, stage on free loopback ports and qualify before switching
staff routes. Keep the CA signing key offline or in private operator
storage.

### Docker Desktop path

Follow `deploy/compose/DESKTOP.md`. Prerequisites are Docker Engine (on
Linux or inside WSL) or Docker Desktop with the Linux container backend,
Docker Compose 2.24.4 or newer, Git, and a
tailnet with MagicDNS and HTTPS enabled. The operator runs the guided
setup, `docker compose run --rm init`, in their own terminal. Never run
it yourself: it asks for the mail password and prints the first
administrator's sign-in link, which is a credential. The stack
publishes no host ports and mounts no host devices. The guide states
that Windows Docker Desktop, a completed enrolment, real mail delivery
and recovery after a restart remain untested on this path; verify them
on a pilot before relying on it.

## 3. Verify truthfully

- systemd: both services active; local app health endpoint responds.
If either fails, read the systemd journal and report the failed step.
- Compose: the `setup` profile completed once; normal startup is up;
loopback ports respond as configured.
- Docker Desktop: run the commands in the guide's "Check the stack"
section. The staff device must show `/` to `127.0.0.2:8080` and
`/app/` to `127.0.0.2:7000/app/` on the recorded hostname, with no
Funnel. If Share is set up, the separate `-share` device must show
Funnel on, for `/s/`, `/v1/shares/` and `/assets/` only.
- With Serve configured: confirm both HTTPS routes respond from the
tailnet, then ask the admin to open the reported URL and finish
sign-in in their browser. Confirm the signed-in app opens at
`/app/`.
- Report the staff URL and exactly which checks passed. Anything not
checked — Serve, browser sign-in, mail delivery — is listed as
pending.

## Platform limits and unverified states — say so

- The systemd installer targets a Linux host with `sudo` and
`systemctl`; the Compose sample builds on a Linux host matching the
target architecture. The guided setup needs Linux containers and is
partly untested (see above).
NixOS and BSD are unsupported.
- Non-default systemd layouts (`PREFIX`/`DATA`/`CONF` overrides) are
rejected by the installer. Linchpin has no Windows program (ADR 0015);
Windows runs the Linux guided setup in WSL, which is not tested.
- Production use with real client data is out of scope: Alpha,
synthetic data only.
- **Unverified unless you checked:** that the chosen ref contains the
installer version you expect; Tailscale Serve/Funnel state on the
host; mail delivery; browser sign-in completion; Docker Desktop
enrolment and reboot recovery.
- `ee/` builds are separate from this install:
`ee/` is source-available under `ee/LICENSE`, not open source, and
official-release builds only. Do not run or redistribute self-built
`ee/` code.
- Staff access is browser-only over the firm's Tailscale network with
sign-in (`PRODUCT.md`); the CLI and MCP are not customer
access paths.

## Sources (relative to repo root)

- `docs/agent-install.md` — agent preflight and both paths.
- `deploy/linux/install.sh` — systemd installer and its input contract.
- `deploy/compose/README.md`, `deploy/compose/DESKTOP.md` — Compose paths.
- `deploy/app/README.md` — manual deployment layouts.
- `README.md`, `PRODUCT.md`, `SECURITY.md`, `ee/LICENSE` — status,
platform policy, security, and licence boundaries.
