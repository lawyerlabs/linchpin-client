# linchpin-app front door — setup and qualification

This runbook covers host-binary qualification. For the Linux staff app and
Auth with Docker, use the [Compose setup guide](../compose/README.md) and
its one-time `setup` profile. The
[full firm container stack](../../docs/adr/linchpin/0015-firm-container-stack.md)
has separate setup and recovery requirements.

This directory contains the deployment artefacts for the Linchpin staff PWA
front door (issue #274, ADR 0014). Auth must register the session-only
linchpin-app audience before this setup can start against it.

---

The [staff workspace spec](../../linchpin/docs/staff-web-workspace.md) and
[approved prototype](../../linchpin/plans/prototypes/current/staff-web-workspace.html)
describe the target PWA interface. This runbook describes the implemented
deployment and qualification setup.

## Architecture

```
Tailscale peer (staff browser)
  │  HTTPS (tailnet TLS)
  ▼
tailscale serve (on the firm server)
  ├── /app/  → http://127.0.0.1:7000/app/  (linchpin-app)
  └── /      → http://127.0.0.1:8080  (auth)

127.0.0.1:7000  linchpin-app
  └── HTTPS → 127.0.0.1:8443 → Auth on 127.0.0.1:8080
              (private loopback TLS proxy)
```

- `tailscale serve` terminates TLS and forwards plain HTTP on loopback.
- Auth and linchpin-app both bind loopback only; no port is reachable from the
  network except through the Tailscale tunnel.
- The root mount forwards to Auth and can include `/internal/v1/*`; a root
  mount alone does **not** exclude internal routes. Before exposing Auth to
  tailnet peers, enforce and verify an explicit deny for `/internal/` on the
  browser-facing path. The supplied Tailscale script does not provide this
  restriction; do not treat this setup as qualified until it is enforced.
- linchpin-app calls Auth over HTTPS. If Auth uses `"tls": "private_firm"` (the
  Linux installer does), Auth serves TLS on loopback itself. Point `auth_origin`
  and `auth_ca_file` at it. No separate proxy is necessary.
- With `"tls": "reverse_proxy"`, provision a TLS proxy bound only to loopback for
  linchpin-app's Auth calls. Its certificate must match `auth_origin` (including an IP SAN when
  using `127.0.0.1`); protect its private key and do not expose this endpoint
  publicly. Configure `auth_ca_file` with its PEM CA bundle. This replaces,
  rather than extends, platform roots for Auth only. Omit the field to use
  platform verification. HTTPS and hostname verification remain mandatory;
  missing, unreadable, empty or invalid CA files fail startup. Product and
  licence clients do not inherit this trust.

---

## Prerequisites

- Tailscale installed and authenticated (`tailscale up`).
- `auth` binary running on `AUTH_PORT` (default 8080) with `--admission`.
- `linchpin-app` binary built from this repository.
- A service credential minted for `linchpin-app`:

```sh
auth-server admission credential \
  --data-dir /var/lib/linchpin/auth \
  --audience linchpin:app:session \
  --product-installation-id lpa_REPLACE \
  --out /etc/linchpin/linchpin-app-credential.hex
```

---

## Setup

1. Copy `example-config.json` to `/etc/linchpin/linchpin-app.json` and fill in
   the real values.  `expected_hostname` must be the exact tailnet hostname
   the firm will use (e.g. `firm-server.tailXXXX.ts.net`).

   The `draft` block is for the Draft plugin. Remove it if the firm does not run
   the Draft service. `credential_file` is an Auth service credential for
   `linchpin:draft:staff`. `editor_dir` is the folder of the editor files. If the
   editor files are missing, staff can still change details and download Word files.

2. Start `linchpin-app`:

```sh
linchpin-app --config /etc/linchpin/linchpin-app.json
```

3. After independently enforcing the browser-facing `/internal/` deny above,
   register the `tailscale serve` mounts (idempotent):

```sh
LINCHPIN_APP_PORT=7000 AUTH_PORT=8080 sh deploy/app/tailscale-serve.sh
```

4. Verify:

```sh
tailscale serve status
# Should show /app/ → http://127.0.0.1:7000/app/
# and         /    → http://127.0.0.1:8080
```

---

## Qualification

Before testing a tailnet, run the synthetic staff-auth HTTPS rehearsal from the
full source checkout with its hosted-service helpers. Set `TMPDIR` to a private
directory under your home if the system temporary directory is group- or
world-writable. The rehearsal uses generated TLS certificates and stub mail,
checks that the staff edge refuses the private Auth route, and proves a signed-in
request succeeds only when Linchpin browser application is configured with the correct local CA.
It does not use Tailscale or publish a listener.

The full source checkout also provides separate opt-in private Serve and Share
Funnel rehearsals from a connected peer or disposable recipient edge. Use a
fresh single-use key in a `0600` file; never put the key itself on the command
line. The Serve rehearsal uses a separate userspace daemon with ephemeral state,
checks certificate issuance separately from peer connectivity and HTTPS, and
verifies sign-out. It does not enable Funnel or change the host's existing node.
The Share Funnel check uses a **different** fresh key and only with explicit
public test approval: it checks public DNS and verified HTTPS, then resets
Funnel and logs out. It does not test publishing or decrypting a Share. The
tailnet must already permit HTTPS and Funnel for the test node; the rehearsal
does not change tailnet policy.

Run these checks with synthetic traffic before accepting the front door.

### 1. Health probe (loopback only)

```sh
curl -si http://127.0.0.1:7000/health
# Expect: 200 ok
```

### 2. Unauthenticated /app/ returns 401 and redirects to /login

```sh
curl -si -H "Host: firm-server.tailXXXX.ts.net" http://127.0.0.1:7000/app/
# Expect: 401, Location: /login (via meta-refresh in body)
```

### 3. Wrong-host request returns 421

```sh
curl -si -H "Host: other.ts.net" http://127.0.0.1:7000/app/
# Expect: 421 Misdirected Request
```

### 4. PWA manifest served without session

```sh
curl -si -H "Host: firm-server.tailXXXX.ts.net" \
  http://127.0.0.1:7000/app/manifest.webmanifest
# Expect: 200, Content-Type: application/manifest+json, Cache-Control: no-store
```

### 5. Service worker served without session

```sh
curl -si -H "Host: firm-server.tailXXXX.ts.net" \
  http://127.0.0.1:7000/app/sw.js
# Expect: 200, Content-Type: text/javascript, Service-Worker-Allowed: /app/
```

### 6. Authenticated /app/ returns 200 (requires a live session token)

```sh
curl -si \
  -H "Host: firm-server.tailXXXX.ts.net" \
  -H "Cookie: __Host-auth-session=LIVE_HEX_TOKEN" \
  http://127.0.0.1:7000/app/
# Expect: 200, Cache-Control: no-store, HTML shell with <main>
```

### 7. Public Sign and Share recipient routes are not mounted

Test from a tailnet peer that Auth `/internal/v1/*` is denied; inspecting
mounts alone is insufficient because `/` is a catch-all. Confirm that
`tailscale serve status` shows no mount for the Sign or Share internal paths.  Recipient routes in the hosted signing adapter and `ee/services/share/`
bind on separate ports with no `/app/` overlap.

---

## Recovery

- **linchpin-app crash:** restart the binary; no session state is held.
- **tailscale serve lost:** re-run `tailscale-serve.sh`; mounts survive daemon
  restart but should be re-verified after a Tailscale upgrade.
- **Wrong firm:** `expected_hostname` mismatch returns 421 to every protected
  request.  Correct the config and restart; no data is at risk.

---

## Tailscale access policy

Restrict the firm server to tailnet peers only.  Example ACL snippet (add to
your tailnet policy):

```json
{
  "action": "accept",
  "src": ["tag:linchpin-staff"],
  "dst": ["tag:linchpin-server:443"]
}
```

Apply the tag `linchpin-staff` to staff devices and `linchpin-server` to the
firm server.  Public internet peers have no route to the server.

## Plan and usage (optional)

Add a `plan` block to the config (see `example-config.json`) to enable
`/app/admin`. Mint one credential per product, bound to its audience:
`linchpin:sign:management` and `linchpin:share:management`. Without the
block, `/app/admin` says plan and usage are not configured. Origins must be
`https://`. Receipts are never logged or echoed.

The `licence` block (#311) also needs `plan.admission`, with the Sign and
Share product installation IDs (`lps_…`). Mint each plan credential with
`--product-installation-id` set to that installation. Before linchpin-app calls
the licensing authority, it asks Auth for `sign.plan.activate` and
`share.plan.activate`. Auth allows only a firm administrator, so other staff
cannot spend a licence code or bind the deployment credential.

The setup app must enrol the credential in `licence.credential_file` with
the licensing authority (`POST /v1/firm/enrol`) before the first purchase and
provision that exact file before linchpin-app starts. An absent, unreadable or
invalid file refuses startup; the service never generates a replacement. After
enrolment, the authority refuses a licence code sent with any other credential,
and the code stays unused. The app's mail does not use this file; it uses
`mail_file`. The Auth product credentials used by
`plan.admission` remain separate and are not the firm licence credential.

## Browser Share (optional)

Add a `share` block to the config to enable `/app/share`. Without it, the
page says Share in the browser is not available yet.

- `staff_origin`: Share's private staff listener. Must be `http://` with a
  literal loopback IP and port, and no path. Start Share with
  `--staff-config` so the listener is bound.
- `credential_file`: 64 lowercase hex characters. Mint it with an Auth service
  credential bound to audience `linchpin:share:staff`. It must differ from the
  Share service's own credential.
- `public_origin`: the recipient site origin (`https://`, no path). Share
  links use it.
- `module_dir`: holds `share.js` and `share_bg.wasm`. Build them with
  `scripts/build-web-share-module.sh`. Each file must be non-empty, at most
  16 MiB, and `share_bg.wasm` must be WebAssembly.

Startup fails with a message that names the field. It never prints a
credential. The browser calls `/app/share/api/...`. linchpin-app checks the
Host and Origin, exchanges the session cookie, and forwards to Share. The
delegated token never reaches the browser.

## Browser Sign (optional, hosted Linchpin API)

The `sign` block uses the hosted Linchpin API mode, not Signing's separate
loopback staff listener. Configure `licence` and an enrolled deployment
before enabling Sign. Deploy compatible Auth and linchpin-app builds together:
older strict clients cannot read the updated internal delegation response.
An older `sign` block with only `module_dir` and `state_dir` leaves Sign
disabled without interrupting Admin or Share; add all three hosted binding
settings together to enable it. Such a block still opens `state_dir` for the
firm details. The guided Compose setup uses it for that purpose.

- `module_dir`: `sign.js` and `sign_bg.wasm` from `scripts/build-web-sign-module.sh`.
- `state_dir`: private writable directory for encrypted drafts and Send and
  invitation recovery state. Use a persistent volume, not an ephemeral
  container layer. Keep this directory outside the firm backup, except the
  two firm settings files; see below. The key and
  records must remain together across restarts; losing the key loses access
  to local drafts and pending status.
- `firm_origin`: bare HTTPS origin of the hosted firm signing service.
- `credential_file`: private Auth service credential bound to
  `linchpin:sign:staff` and the `installation_id` below, not a management token.
- `installation_id`: Sign product installation ID (`lps_` plus 32 lowercase
  hex characters). The commercial deployment and firm credential come from
  `licence` and are never taken from browser requests.
- `mail`: how invitations are sent. Without it staff can prepare drafts but
  cannot Send. The hosted firm must also have a filing destination and
  signing-link base configured. Use one of two forms:
  - `{ "executable": "/usr/sbin/sendmail" }`: absolute path to the firm's
    synchronous sendmail-compatible executable.
  - `{ "smtp": { "host": "smtp.example.invalid", "port": 587, "tls": "starttls",
    "username": "sign", "password_file": "/run/secrets/smtp", "from":
    "sign@example.invalid" } }`: SMTP submission. `tls` is `implicit` (usually
    465), `starttls` (usually 587), or `plain` (loopback hosts only, such as a
    local relay). The server certificate is always verified against the system
    trust store. `password_file` is an absolute path to a file that holds only
    the password or API key; it is read at start-up, and a missing, unreadable
    or empty file refuses the start. The file must be private. On Linux and
    macOS it is a regular file, not a link, owned by the service user or root,
    with no group or other access (mode 0600 or 0400). On Windows only the
    service user and SYSTEM can access it. Docker secrets with the default mode
    0444 are refused. Set the secret owner to the service user and the mode to
    0400. For a file-based Compose secret, set them on the host file. Omit `username` and `password_file` together for a relay
    without authentication. `from` is the envelope sender and the `From`
    header. AUTH uses PLAIN, or LOGIN when PLAIN is not
    offered; OAuth2 is not supported. A message with non-ASCII text is sent
    only to a server that offers 8BITMIME, and is refused otherwise.

  To use the mail setting of Auth, set the top-level field `mail_file` instead of
  `mail`. It is the absolute path of a private file that holds one of these two
  forms, or `"disabled"`. The file has the same access rules as `password_file`.
  The service does not start with both fields, or if it cannot read the file.

  With SMTP, a message counts as accepted only after the server replies to the
  end of the message. A refusal at any step is a failure. No reply after the
  message was sent is uncertain and is never resent automatically.

Sign acceptance means the signing service recorded the dispatch. Invitation
acceptance means the local mail server or SMTP server accepted the message, not that a
recipient received it. After loss of a response, use **Check status**; do not
create a fresh request to work around an unknown result. For an accepted Send,
**Send pending invitations** attempts only invitations not started previously.
Never resend an uncertain invitation without reconciliation. Signers can sign in
any order. Signing in sequence needs a paid Sign plan. The app emails the
signed PDF to each signer. It emails the sender the signed PDF, signing
certificate page and audit log, if they fit in one message. Live delivery is
not qualified. These settings are not installed-Windows qualification evidence.

## Record (optional)

Record saves staff recordings on this server and makes transcripts here. No audio or text leaves
the server. Without a `capture` block, staff do not see Record.

```json
"capture": {
  "data_dir": "/var/lib/linchpin/linchpin-app-capture",
  "model_dir": "/opt/linchpin/whisper"
}
```

- `data_dir`: a private, writable, persistent directory for this process only. It holds encrypted
  recordings and `capture.key`. Keep them together: without the key, the recordings cannot be read.
  If the key is missing while recordings exist, Capture is unavailable and no new key is made.
- `model_dir`: a read-only directory with `config.json`, `tokenizer.json` and `model.safetensors` of a
  multilingual [OpenAI Whisper](https://huggingface.co/openai) model. The English-only `.en` models do
  not work. Guided setup downloads and checks a pinned model. For a manual install, compare the
  SHA-256 of `model.safetensors` with the value the publisher shows.
- **Unavailable:** a missing or damaged model, or an unusable `data_dir`, does not stop the app. The
  app checks the model at each start with one second of silence, and again each minute until it passes.
  Until then staff cannot start a recording, saved recordings can be listed and deleted, and waiting
  parts stay waiting. **Admin > Recording** says why.
- **Memory:** after the app dies three times on one part, that part is marked as failed and its audio is
  kept. After it dies three times while it checks the model, it stops checking: replace the model files,
  or delete `data_dir/model-check`.
- **Stop:** the app stops cleanly on SIGTERM, so `docker stop` and a restart lose no saved part and do
  not count as a death.
- Staff need HTTPS and a current Chrome or Edge.
- **Backup:** guided stack backups in format 6 include the default recording folder, its key and the
  model. For a manual install, stop Linchpin before backing up the whole recording folder. Keep the
  backup private: it contains the key that opens the recordings.
- **Space:** about 15 MB for each hour, until the audio expires. Only audio with a finished transcript
  expires: audio of a failed transcription is kept, and counts towards the person's storage, until it
  is transcribed or its owner deletes it. Transcripts stay until staff delete them.
- **Notice:** set the firm's own text on **Admin > Recording**.
- **Trial data:** Capture is unavailable while `data_dir` holds a `capture.sqlite` file from the trial,
  because it is not encrypted. Move it to a safe place.

## Convert (optional)

The `convert` block turns on Convert: a signed-in person changes one typed PDF or Word file to text on this host,
and sees the text beside the original page. It does not read scans. Without the block, the menu does not show it.

- `module_dir`: `convert.js` and `convert_bg.wasm` from `scripts/build-web-convert-module.sh`. A missing file stops
  the start.

Convert keeps no file and needs no other folder. Keep about 1.2 GB of memory free for it. The host must be Linux. A
proxy in front of the app must accept a body of 32 MB, must not write the body to disk, and must wait 60 seconds for
an answer. The proxy of `deploy/compose` does not do this yet, so do not turn Convert on there.

## Firm settings without Sign (optional)

The firm name, address, lawyers and invitation text are in two files: `firm-settings.bin` and its key,
`firm.key`.

- Without a `firm_settings` block, they are in `sign.state_dir`. If there is no `sign` block, firm
  settings are not available.
- Set `firm_settings.state_dir` to a private, persistent directory to use firm settings without Sign.
- If you add the block to a deployment that has settings in `sign.state_dir`, stop linchpin-app and
  move both files first. Otherwise startup refuses, so that the firm never sees empty settings.

The firm backup must include both files. It must include the filed Sign records,
`sign.state_dir/records/`, with the key that encrypts them, `sign.state_dir/draft.key`. The guided
setup backup also includes Sign drafts and requests that are not filed yet.

## Local model test

Under `assistant`, set `loopback.base_url` to the local runtime's literal loopback
HTTP origin and `loopback.model` to its model identifier. Use a short, public
model label. Never put a credential or private path in the model field.

For administrator tests, mint a dedicated Auth service credential for
`linchpin:ai:management` bound to a product installation ID (`lps_` followed by
32 lowercase hexadecimal digits). Set `assistant.management.installation_id`
to that ID and `assistant.management.credential_file` to the protected file
containing the credential. Restart the app. Omit the management object and
restart to disable tests. The development setup creates the binding only.
It supplies neither a runtime nor a Chat licence.

Settings → Tools → AI requires a readable Share plan with the Chat grant
for testing. The test sends only “Reply with the word ready.” to the configured
runtime. It reports whether a response arrived without displaying its text.
Auth may require a five-minute wait after repeated tests.
