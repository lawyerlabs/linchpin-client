# Install Linchpin with your AI agent

Paste the GitHub link to this page into an agent that can run commands on the
target Linux server. Tell it to follow the guide. The installer sets up Auth
and the Linchpin web shell for staff access over Tailscale.

## Set expectations

Agent, tell the operator before you start:

> For a fresh install, have the first admin's display name and email ready.
> They'll need access to that inbox to sign in. I'll detect the Tailscale
> hostname and check whether the host already has a usable mail transport.
> I'll ask for any missing settings and get your approval before changing the
> host. I'll run the installation and verify the routes, then ask the admin to
> complete sign-in in their browser.

## Check the server

- Confirm you are on the intended Linux host and have Docker Compose access
  for Compose or systemd and sudo access for the systemd installer.
  Check for Git, Bash, curl, OpenSSL, Python 3, flock, a C compiler and linker for
  SQLite, and Rust 1.95 or newer. The installer can install rustup if Cargo is
  missing. Get approval before installing dependencies or running sudo.
- Check `tailscale status --json` for the host's DNS name. Confirm Tailscale
  HTTPS and Serve are available. Review `tailscale serve status` before
  changing the root and `/app/` mounts. If another service owns either mount,
  resolve that with the operator first. Use Tailscale Serve for staff access.
- Check for an existing Linchpin installation. For systemd, check ports 7000,
  8080 and 8443. For Compose, identify two free loopback ports. Preserve existing Auth
  state and config. Get approval for restarting existing services.
- Reuse an existing Auth mail configuration or a known working
  sendmail-compatible command. For a fresh install with that command, set
  `SENDMAIL` to its absolute path. Otherwise ask for the SMTP submission host
  and sender. The default is port 587 with STARTTLS. If SMTP authentication
  is required, set `SMTP_USER` and `SMTP_PASS_FILE`. Have the operator
  provision a private file and provide its absolute path. The installer
  copies it into `/var/lib/linchpin/mail`, in a mode-0600 file that only the
  service account can read. Keep password contents and sign-in codes out of
  chat, Git and logs.
- Auth and the app read one mail setting, `/var/lib/linchpin/mail/mail.json`. A
  repeated run of the installer moves an earlier setting there. If Auth and Sign
  use different mail servers, the installer shows both and stops. Ask the
  operator which one to keep, then set `MAIL_SETTING` to `auth` or `sign`.
  An earlier version cannot read the moved setting.
- If mail is not ready, a Compose install can run with email off, and the
  first admin can sign in with a one-time link. The admin or operator must run
  the link command in their own terminal. Never run it yourself: the output is
  a credential. See [the Compose guide](../deploy/compose/README.md#sign-in-the-first-administrator).

## Choose the deployment path

Use the [Docker Compose sample](../deploy/compose/README.md) when deploying
with Docker. On Docker Desktop, use the
[desktop guide](../deploy/compose/DESKTOP.md) instead. The operator runs its
guided setup in their own terminal. For the Compose sample, run the offline `setup` profile once with the confirmed admin
name and email, then start the runtime services with normal Compose startup.
For a replacement, stage the new stack on free loopback ports and qualify it
before switching the staff routes. Use the systemd installer below for a
dedicated Linux host.

## Run the systemd installer

Use a full checkout from the same GitHub ref as this guide. Confirm the ref
and show the operator what will change before running the installer. It builds
Auth and the app, installs binaries and configuration, enables two systemd
services and configures the Tailscale Serve mounts.

Run from the checkout as the operator's normal user with sudo access:

```sh
bash deploy/linux/install.sh
```

Pass the confirmed inputs as environment variables per the comments at the
top of [the installer](../deploy/linux/install.sh). The script prompts for
missing fresh-install settings. Use `SKIP_SERVE=1` if the operator has
authorized only the local setup.

Build only the packages the installer selects. The enterprise source under
`ee/` is subject to [its own licence](../ee/LICENSE). Sign and Share browser
modules require separate builds using the repository's module build scripts.

## Verify access

- Confirm both services are active and the local app health endpoint responds.
  If either fails, check its systemd journal and report the failed step.
- With Serve configured, confirm both HTTPS routes respond from the tailnet.
  Ask the admin to open the reported URL and finish sign-in in their browser.
  Verify that the signed-in app opens at `/app/`.
- Report the staff URL and which checks passed. If Serve or browser sign-in
  remains pending, tell the operator exactly what is pending.

See [manual deployment](../deploy/app/README.md) for other layouts.
