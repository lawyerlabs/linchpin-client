# Install the Linchpin staff app with Compose

This sample runs Auth and the web app behind a loopback-only edge for
Tailscale Serve. The private Auth admission listener stays inside the
shared container network namespace. The app and edge have no Auth state
mount. This sample builds local images for the app shell and Auth.

For most firms, the [guided setup](DESKTOP.md) is simpler. It runs on Windows,
Mac and Linux, and has its own Tailscale device inside Compose. Use this sample
if the Linux host already runs Tailscale and you want to use its address.

To test the images built from `dev`, with External Plugins, use the
[test stack](DEV.md). To install or update from a signed release, see
[RELEASE.md](RELEASE.md).

## Check the host

Use the [agent guide](../../docs/agent-install.md) for operator preflight.
Confirm Docker Compose access and a trusted source ref. Record the existing
Tailscale Serve configuration and compare the staff URL against the local
node's DNS name. Check for Funnel on that hostname, including other ports.
Pick a fresh, uniquely named directory under `~/stacks`,
a unique lowercase Compose project name, and two free loopback ports. For replacement
installs, keep the current services and routes available while testing on the
temporary ports. Keep the stack files and credentials outside Git.

## Prepare the stack

On a Linux build host matching the target architecture, set `STACK` to the
new directory and `LINCHPIN_IMAGE` to a unique local image tag. From Bash in the source
checkout, with the Rust and C toolchains installed, run:

```sh
umask 077
mkdir -p "$STACK"/{build,auth-config,auth-state,app-config}
cp deploy/compose/{compose.yaml,edge.conf,bootstrap.sh} "$STACK/"
cp deploy/compose/Dockerfile LICENSE-MIT LICENSE-APACHE NOTICE "$STACK/build/"
. ./scripts/cargo-cache-env.sh
cargo build --release --locked -p linchpin-auth-server -p linchpin-app
cp "$CARGO_TARGET_DIR"/release/{auth-server,linchpin-app} "$STACK/build/"
docker build -t "$LINCHPIN_IMAGE" "$STACK/build"
```

Use a build host with a glibc version supported by the runtime base. If
installing on a separate host, transfer and load the built image there. In
the stack directory, create a mode-0600 `.env` containing `LINCHPIN_IMAGE`
(the built image tag), `RUN_UID` and `RUN_GID` (the numeric non-root owner of
the stack directories), and `AUTH_HOST_PORT` and `APP_HOST_PORT` (the two
free ports). Use `docker compose -p "$PROJECT"` in this directory. Pull the
pinned edge image if it is absent locally:

```sh
docker pull nginx@sha256:7fc0fb4af7bf006aeb31aea88069976060f8f0a0a86b667126742cc17f4e31ae
```

## Configure and initialize Auth

Provision a local TLS CA and Auth server certificate with `IP:127.0.0.1` in
its subject alternative names. For a fresh installation with no existing CA,
run the following from the new stack directory with `umask 077`:

```sh
mkdir -m 700 tls-ca
openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj /CN=linchpin-local-ca \
  -keyout tls-ca/ca-key.pem -out auth-config/ca.pem
openssl req -new -newkey rsa:2048 -nodes -subj /CN=linchpin-auth \
  -keyout auth-config/auth-key.pem -out tls-ca/auth.csr
printf 'subjectAltName=IP:127.0.0.1\n' > tls-ca/auth.ext
openssl x509 -req -in tls-ca/auth.csr -CA auth-config/ca.pem \
  -CAkey tls-ca/ca-key.pem -CAcreateserial -days 825 -extfile tls-ca/auth.ext \
  -out auth-config/auth-cert.pem
cp auth-config/ca.pem app-config/ca.pem
```

Keep the CA signing key offline or in private
operator storage outside the mounted directories. Make the TLS files and configs readable by the chosen UID.
Track the leaf expiry and renew it using the same CA before it expires.

Create `auth-config/auth.json` using the confirmed Tailscale hostname and
mail settings. This example uses SMTP submission. Provision the password
from a private file with mode 0600. The chosen UID must own the file. Auth
does not start if the file has group or other access, or is a link. For a
relay without authentication, omit both `username` and `password_file`.

```json
{
  "server_address": "https://staff.example.ts.net",
  "rp_id": "example.ts.net",
  "allowed_origins": ["https://staff.example.ts.net"],
  "tls": "private_firm",
  "private_tls": {
    "certificate": "/instance/config/auth-cert.pem",
    "key": "/instance/config/auth-key.pem",
    "ca": "/instance/config/ca.pem"
  },
  "bind_address": "127.0.0.1:8443",
  "staff_bind_address": "127.0.0.1:8080",
  "data_directory": "/instance/state",
  "email_delivery": {
    "smtp": {
      "host": "smtp.example.invalid",
      "port": 587,
      "tls": "starttls",
      "from": "auth@example.invalid",
      "username": "auth",
      "password_file": "/instance/config/smtp-password"
    }
  }
}
```

### Run without email

If no mail relay is ready, set `"email_delivery": "disabled"` in place of the
SMTP block. An omitted setting is an error; this must be a decision.

With email off:

- Auth sends no sign-in codes and no notices.
- Only a person who has a passkey can sign in. New staff cannot sign in.
- If the sole administrator loses their passkey, use the host recovery procedure below.

To turn email on later, replace `"disabled"` with the SMTP block and restart
Auth. Queued sign-in notices are then sent.

### Run setup

Run the offline setup service with the `setup` profile. Export the confirmed
first admin's name and email for this invocation. They are needed for fresh
bootstrap and recovery before the installation ID is saved.

```sh
docker compose -p "$PROJECT" --profile setup run --rm --interactive=false \
  -e ADMIN_EMAIL -e ADMIN_NAME init
```

Setup creates the first admin and Auth identity together, writes the ID to
`app-config/auth-installation-id`, and mints `app-config/app.credential`.
A completed setup can be rerun without admin inputs. If initialization
committed but the ID was lost, rerun with the same first admin name and
email. If recovery fails, preserve the files for diagnosis. Keep the app
credential private.

Start the runtime services without the setup profile. Auth opens the
initialized store and its `--admission` flag enables private app admission.

Create `app-config/app.json`, substituting the actual installation ID and
the same hostname used in Auth:

```json
{
  "listen": "127.0.0.1:7000",
  "auth_origin": "https://127.0.0.1:8443",
  "auth_ca_file": "/instance/config/ca.pem",
  "auth_installation_id": "lpa_REPLACE_WITH_ACTUAL_ID",
  "audience": "linchpin:app:session",
  "service_credential_file": "/instance/config/app.credential",
  "expected_hostname": "staff.example.ts.net"
}
```

## Sign in the first administrator

If email works, the first administrator can sign in with an emailed code.
If email is off or does not work, use a one-time link instead. The staff
address must already be reachable, so do the next section first.

**Warning:** the link is a credential. Run the command in your own terminal.
Do not run it through an agent, a CI job or a tool that keeps the output.

```sh
docker compose -p "$PROJECT" run --rm admin-link
```

1. Open the link in a browser on a staff device.
2. Select **Create passkey and sign in**.
3. Complete the passkey prompt. Settings opens.
4. Open `/passkeys` and register a second passkey on another device.

The link works once and expires after 15 minutes. A new link cancels the
earlier one. If you cancel the passkey prompt, you can use the same link
again. After any completed sign-in, the command makes no more links.

## Verify and switch staff access

Run `docker compose -p "$PROJECT" config --quiet` and
`docker compose -p "$PROJECT" up -d`. Check that the services stay running
and that `/health` on the app's published loopback port returns 200. Send
the intended staff hostname in the Host header when checking `/app/`; an
unsigned session returns 401. Check the filtered Auth staff port and confirm
private Auth endpoints return 404.

For a replacement, agree on downtime and retain the previous stack and
routing for rollback. Where the existing staff routes already point to
dedicated loopback ports, stop the old services and rebind the new Compose
edge to those ports. Recreate all three Compose services together so they
join the replacement edge namespace. For a fresh staff route, configure
only the approved Tailscale Serve mounts, with Auth staff at `/` and the
app at `/app/` using [the existing helper](../app/tailscale-serve.sh) and
the selected host ports. Check the final routes and ask the admin to verify
mail delivery and authenticated `/app/` from a staff device.

### Recover the sole administrator on the host

A person with access to the host's Auth state can issue a recovery link. Protect
that access as administrator authority. Run this in a private terminal on the
firm host, from the Compose directory, with the same project and environment as
the running stack. Do not record terminal output or paste the link into logs.

```sh
docker compose -p "$PROJECT" --profile setup run --rm --no-deps --interactive=false \
  --entrypoint /opt/linchpin/bin/auth-server admin-link recover-admin --config /instance/config/auth.json
```

Issuing the link immediately revokes the sole active administrator's sessions
and passkeys, cancels pending sign-in ceremonies and recovery grants, and records
a high-severity host recovery event. It refuses if there is not exactly one active
administrator. The link expires in 15 minutes, works once, and registers a new
passkey before creating a session. Reissue it if it expires or output fails;
only the latest link works. Use the link on a staff browser with access to the
firm's tailnet. A successful recovery does not establish tailnet membership or
repair email. This host authority cannot recover a lost host or backup key.

### Offboarding boundaries

Disable the member in People. Auth revokes their browser sessions and pending
sign-in state, and refuses admission for the inactive member; the last active
administrator cannot be disabled. Separately disable the linked Share sender
using Share administration: Share blocks disabled senders and retires their old
devices and unused enrolment codes before re-enabling them. Existing recipient
links and shares are not automatically revoked by disabling a staff member;
review and revoke those separately where required. Remove the person and their
devices from the tailnet in Tailscale administration; Linchpin does not do that.
Tailnet membership and a real network denial require verification in the firm's
Tailscale environment.
