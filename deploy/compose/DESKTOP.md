# Install the staff app on Docker Desktop (no PowerShell)

This runs Auth and the web app inside Docker Desktop with Tailscale as a
separate staff device in Compose. It needs no PowerShell: every step is a
`docker` / `docker compose` command run from a shell. The PowerShell
installer that previously automated these steps is not shipped; the manual
polling, prompting and verification below replaces it. See
[Limitations](#limitations) for what is not automated.

Prerequisites: Docker Desktop with the Linux container backend, Docker
Compose 2.24.4 or newer, and a Tailscale tailnet with MagicDNS and HTTPS
enabled. Have the first admin's name and email ready, plus an SMTP STARTTLS
submission relay and sender. Without a relay, you can set up Auth with email
off and add the relay later.

Pick a fresh project/device name, e.g. `linchpin-staff`, and a stack
directory, e.g. `~/stacks/linchpin-staff`. The stack files and credentials
stay outside Git.

## Build the image

From the source checkout root:

```sh
docker build --tag local/linchpin-staff \
  --file deploy/compose/Dockerfile.desktop .
```

## Prepare the stack

```sh
STACK="$HOME/stacks/linchpin-staff"
mkdir -p "$STACK"
cp deploy/compose/{compose.yaml,compose.desktop.yaml,serve.json,bootstrap.sh,desktop-setup.py,desktop-config.py} "$STACK/"
printf '%s\n' \
  'TS_HOSTNAME=linchpin-staff' \
  'LINCHPIN_IMAGE=local/linchpin-staff' \
  'RUN_UID=10001' \
  'RUN_GID=10001' \
  'AUTH_HOST_PORT=8444' \
  'APP_HOST_PORT=7000' > "$STACK/.env"
```

The host ports above are placeholders: the base `compose.yaml`
interpolates them before the desktop overlay removes all published ports.
The desktop stack publishes no host ports and mounts no host devices.

Check the merged configuration before starting anything:

```sh
docker compose --project-directory "$STACK" --env-file "$STACK/.env" \
  -p linchpin-staff \
  -f "$STACK/compose.yaml" -f "$STACK/compose.desktop.yaml" config --quiet
```

Confirm the rendered config shows no `ports:` or `devices:` on any service.

## Enrol the Tailscale device

```sh
docker compose --project-directory "$STACK" --env-file "$STACK/.env" \
  -p linchpin-staff \
  -f "$STACK/compose.yaml" -f "$STACK/compose.desktop.yaml" up -d edge
```

Poll the device until it reports a DNS name, approving the browser prompt
when one appears:

```sh
docker compose --project-directory "$STACK" --env-file "$STACK/.env" \
  -p linchpin-staff \
  -f "$STACK/compose.yaml" -f "$STACK/compose.desktop.yaml" \
  exec -T edge tailscale --socket=/tmp/tailscaled.sock status --json
```

When `BackendState` is `Running` and `Self.DNSName` is present, record the
hostname (without the trailing dot). If `AuthURL` appears, open it in a
browser and approve the new device in the firm's tailnet. Resume after
approval; the device registration persists in a Docker volume.

## Configure and initialize Auth

Check whether setup is needed:

```sh
docker compose --project-directory "$STACK" --env-file "$STACK/.env" \
  -p linchpin-staff \
  -f "$STACK/compose.yaml" -f "$STACK/compose.desktop.yaml" \
  --profile setup run --rm -T init --status
```

It prints `configured` and `initialized` booleans. Collect the setup
settings with `desktop-config.py`, which prompts on the terminal and
reads the SMTP password without echo. The password never appears in
command arguments, shell history or a host file; the JSON goes only to
stdout, piped into the setup container:

```sh
python3 deploy/compose/desktop-config.py \
  | docker compose --project-directory "$STACK" --env-file "$STACK/.env" \
      -p linchpin-staff \
      -f "$STACK/compose.yaml" -f "$STACK/compose.desktop.yaml" \
      --profile setup run --rm -T init
```

Leave the admin fields blank when re-running an already-initialized
stack, and leave the SMTP host blank when Auth is already configured. For a
new stack without a relay, leave the SMTP host blank and answer `y` to run
with email off. See [Run without email](README.md#run-without-email) for the
limits. To add the relay later, run the same command with the SMTP settings,
then restart `auth`. If
initialization committed but the installation ID was lost, re-run with
the same first admin name and email.

## Start and verify

```sh
docker compose --project-directory "$STACK" --env-file "$STACK/.env" \
  -p linchpin-staff \
  -f "$STACK/compose.yaml" -f "$STACK/compose.desktop.yaml" \
  up -d edge auth app
```

Verify inside the edge container:

```sh
docker compose --project-directory "$STACK" --env-file "$STACK/.env" \
  -p linchpin-staff \
  -f "$STACK/compose.yaml" -f "$STACK/compose.desktop.yaml" \
  exec -T edge wget -q -O /dev/null http://127.0.0.1:7000/health
docker compose --project-directory "$STACK" --env-file "$STACK/.env" \
  -p linchpin-staff \
  -f "$STACK/compose.yaml" -f "$STACK/compose.desktop.yaml" \
  exec -T edge wget -q -O /dev/null http://127.0.0.1:8080/login
docker compose --project-directory "$STACK" --env-file "$STACK/.env" \
  -p linchpin-staff \
  -f "$STACK/compose.yaml" -f "$STACK/compose.desktop.yaml" \
  exec -T edge tailscale --socket=/tmp/tailscaled.sock serve status --json
```

The Serve output must show `/` proxied to `http://127.0.0.1:8080` and
`/app/` to `http://127.0.0.1:7000/app/` on the recorded hostname, with no
Funnel. Open `https://<hostname>/login` from a staff device and complete
email-code sign-in before handing the stack to the firm.

If email is off or does not work, sign in the first administrator with a
one-time link. Read the
[warning and steps](README.md#sign-in-the-first-administrator) first. Run this
in your own terminal:

```sh
docker compose --project-directory "$STACK" --env-file "$STACK/.env" \
  -p linchpin-staff \
  -f "$STACK/compose.yaml" -f "$STACK/compose.desktop.yaml" \
  exec auth /opt/linchpin/bin/auth-server bootstrap-link --config /instance/config/auth.json
```

## Limitations

- No shipped installer automates the polling, prompting, health checks or
  Serve verification the PowerShell script performed; the steps above are
  manual and must be re-run after interruptions with the same project name
  and stack directory.
- The SMTP password is entered interactively via `desktop-config.py`
  (terminal prompt, no echo) and piped to the setup container on stdin.
  It is never placed in command arguments, shell history or a host file;
  do not substitute a hand-written `printf` or shell variable for it.
- The private Auth API stays on container loopback and the stack publishes
  no host ports. Auth and the app share the Tailscale sidecar's network
  namespace, with state in Docker-managed volumes.
- Windows Docker Desktop, actual node enrolment, real SMTP delivery and
  reboot recovery remain untested on this path; verify them on a pilot
  before relying on it.
