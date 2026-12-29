# LinchpinShare operations runbook (stage 7)

This runbook covers standalone Share deployment and verification. The [firm-stack ADR](../adr/linchpin/0015-firm-container-stack.md) governs the target PWA deployment, including separate staff and public recipient hostnames.

**Status:** Stage 7 operations guide for the Rust Share service (`ee/services/share`). Isolated synthetic deployment evidence is recorded separately; public DNS, public CA issuance and production deployment are not claimed. Synthetic fixtures only; no credentials, tokens or client data appear here.

## 1. What runs

| Piece | Where | Notes |
|---|---|---|
| `share-server` (serve + admin) | `/opt/share/bin/` in the backend image (`debian@sha256:e67ee…`, bookworm slim), mounted read-only | Runs as `10001:10001`, `read_only: true`, `cap_drop: ALL` |
| Viewer module | `/opt/share/viewer/viewer.js`, `viewer_bg.wasm` | Verified by `manifest.sha256`; service **refuses to start** without these files |
| SQLite database + ciphertext | `/state/share.sqlite`, `/state/blobs/` (writable volume, **outside Git**) | DB file, `share.sqlite-wal`, `share.sqlite-shm`, and one blob folder per share |
| Caddy reverse proxy | `proxy` service on private Docker network `10.197.0.0/28` | TLS ends here; backend sees plain HTTP/1.1 on internal network only |
| Runtime env files | Outside Git | Never committed; authoritative for all paths and IPs |

Compose file: `deploy/share/compose.yaml`. Environment template: `deploy/share/example.env` (copy outside Git and fill in production values).

### 1.1 Private staff listener (optional, issue #284)

Set `--staff-config FILE` to mount the staff share routes (`/staff/v1/shares`) on a private
loopback listener. Unset: the staff routes do not exist. The file is JSON with these keys:

| Key | Meaning |
|---|---|
| `listen` | Literal loopback socket address, for example `127.0.0.1:7983`. Any other address is refused. |
| `auth_origin` | Auth admission origin (HTTPS). |
| `auth_installation_id` | Auth installation ID (`lpa_` + 32 lowercase hex). |
| `product_installation_id` | Share product installation ID (`lps_` + 32 lowercase hex). |
| `binding_firm_id` | Firm ID that the admission response must echo. |
| `staff_service_credential_file` | Path to the staff service credential, read once at start. Keep it outside Git. |

Staff tokens use audience `linchpin:share:staff`. A management token fails on these routes and
the reverse. Each staff publish creates the Share device for the Auth device on first use, inside
the gated write after Auth allows it. Reads never create a device. An Auth device already linked
to another sender is refused.

## 2. TLS, HSTS and the trusted proxy boundary

**TLS.** Caddy terminates TLS. The backend (`server:8080`) is never published directly.

- `--public-url` must be an `https://` origin (scheme and host only — no path, query, credentials). The service enforces this at start-up. The only exception is a literal loopback address, for tests.
- Production Caddyfile (`deploy/share/Caddyfile`) uses a **public CA** (ACME). `tls internal` (`deploy/share/Caddyfile.test`) is for isolated QA containers only.

**HSTS.** `deploy/share/proxy.conf` sets `Strict-Transport-Security "max-age=31536000"` on every response via Caddy's `import`. This is the production path; `Caddyfile.test` imports the same `proxy.conf`.

**The trusted proxy boundary.** The service reads `X-Forwarded-For` only when the TCP peer is in `--trusted-proxy ADDR[/BITS]` (`ee/services/share/src/net.rs`):

1. TCP peer must be in the trusted list; otherwise the socket address is used directly.
2. Multiple `X-Forwarded-For` headers are read as one comma-separated list, **right to left**.
3. Trusted addresses are skipped; the **first non-trusted address** is the client.
4. Entries may be a bare address, `addr:port`, or bracketed IPv6. An unparseable entry stops the walk at the last trusted hop.
5. IPv4-mapped IPv6 peers are treated as their IPv4 address.

`deploy/share/proxy.conf` replaces any incoming `X-Forwarded-For` with `{remote_host}`, so the header contains the client address; the TCP peer is the trusted Caddy container.

**Deployment rule:** `--trusted-proxy ${SHARE_PROXY_IP}` (a single address, /32 or /128). Never trust a range wider than the proxy.

| Misconfiguration | Effect |
|---|---|
| Proxy IP not in list | All requests appear to come from the proxy IP; rate-limit buckets merge and audit IPs are wrong |
| Trust too broad | A direct caller can forge the IP in the audit and evade per-address rate limits |

**Rate limit** (public surface, `ee/services/share/src/net.rs`): `public_requests_per_minute` (default 120) per IPv4 address or IPv6 /64. Each IPv4 /24 or IPv6 /48 block gets 16× the per-address limit (`BLOCK_FACTOR = 16`) so one block cannot exhaust the group table and lock out everyone else. Changeable via `admin limits set public_requests_per_minute` (§5).

## 3. Logging and privacy

The service logs to stderr, one access line per request:

```
INFO METHOD <route-template> <status> <ms>ms <size>B
```

The **route template** (e.g. `/v1/shares/{id}/claim`) is logged, never the concrete path, query string, headers or body. Never logged: share IDs, tokens, proofs, enrolment codes, passwords, recipient IP addresses. Recipient IPs go **only** into audit events, which the firm owns.

Every response carries fixed headers: `Cache-Control: no-store`, `Referrer-Policy: no-referrer`, `X-Content-Type-Options: nosniff`, `Cross-Origin-Opener-Policy: same-origin`, and CSP `default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; style-src 'self'; img-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'`. No CORS header is ever sent.

Caddy discards its own request/error logs (`output discard` in both Caddyfiles) so request paths never reach a log store. Container stderr is still a log: keep it inside the operator's controlled log store.

`admin events --format csv` guards against spreadsheet formula injection (leading `'` before `=`, `+`, `-`, `@`, tab, CR). Treat audit CSV exports as personal information under PIPEDA (§6.11): they carry client IPs.

## 4. State ownership and mode

- The **firm** owns `/state`: the SQLite database (`share.sqlite`) and ciphertext blob folders (`/state/blobs/<share-id>/<object>.<part>`).
- The database runs in **WAL mode** (`PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000`): admin commands can connect while the service runs.
- Blob folders are subordinate; the sweeper removes orphaned folders, so a stray folder is not an incident.
- **Tombstones are permanent.** A purged share ID cannot be reused; audit retention never deletes a tombstone.
- Runtime env files and state live outside Git. Keep credentials, blobs and keys out of Git (AGENTS.md).

## 5. Runtime administration

Admin commands connect directly to the database (`--db FILE`) and work while the service runs. Run them as UID 10001 to preserve state ownership. They never touch ciphertext. For Compose, prefix commands with `docker compose --env-file /absolute/runtime/runtime.env -f deploy/share/compose.yaml exec -T server /opt/share/bin/share-server admin --db /state/share.sqlite`. Protect enrolment output and audit exports; do not send them to general logs.

```sh
share-server admin --db /state/share.sqlite <command>
```

| Task | Command | Behaviour |
|---|---|---|
| List senders | `sender list [--after SENDER_ID]` | JSON page of sender IDs, display names and disable times. Pass the returned `next_after` as `--after` until it is null. Times are Unix seconds. |
| Add a sender | `sender add --name NAME --email EMAIL` | Prints the sender ID |
| Enrol a device | `enrol --sender SENDER_ID --secret-fd FD` | Writes a **single-use** code (128-bit grouped base32), valid **15 minutes**, only to the pipe at descriptor `FD`. See [Get an enrolment code](#51-get-an-enrolment-code). |
| List devices | `devices [--sender SENDER_ID]` | One JSON object per line, including `revoked_at` and `revoke_reason` |
| Revoke one device | `revoke-device DEVICE_ID` | **Permanent.** Device must enrol again. |
| Stop a sender | `sender disable SENDER_ID` | Disables every device of that sender at once |
| Enable a sender | `sender enable SENDER_ID` | Revokes the old devices and pending codes. The sender must enrol again. |
| Export the audit | `events [--since TIME] [--sender SENDER_ID] [--format jsonl\|csv]` | Streams to stdout. `TIME` like `2026-12-13T10:00:00Z` |
| Audit retention | `retention show` / `retention set DAYS` | Default 365 days; 1–36 500 allowed |
| Limits | `limits show` / `limits set NAME VALUE` | Applies within a minute (sweeper reloads limits each pass) |

### 5.1 Get an enrolment code

`share-cli` needs an enrolment code. Staff who publish in the browser do not. `enrol` needs
`--secret-fd`, and the descriptor must be a pipe (3 or greater, Linux only).

**Warning:** The code is a credential. The command below shows it on your screen. Do not run it
through an agent or a tool that keeps the output.

For the Compose deployment, replace `SENDER_ID` and run:

```sh
docker compose --env-file /absolute/runtime/runtime.env -f deploy/share/compose.yaml exec -T server \
  sh -c '/opt/share/bin/share-server admin --db /state/share.sqlite enrol --sender SENDER_ID --secret-fd 3 3>&1 1>&2 | cat'
```

The code goes to standard output. The sender ID and expiry time go to standard error. Give the
code to the sender over a trusted channel. `share-cli` redeems it at `POST /api/v1/devices/enrol`.
The redirection was tested on a host with a synthetic database, not inside the container.

### 5.2 Set up a plan before the first publication

Share refuses to complete a publication without a plan. The guided setup in
[DESKTOP.md](../../deploy/compose/DESKTOP.md) does these steps. For the deployment in this runbook:

1. Make a lowercase UUID for this deployment, for example with `cat /proc/sys/kernel/random/uuid`.
2. As UID 10001, save `{"deployment_id":"UUID","keys":{}}` as `plan.json` in the state directory.
3. Set `SHARE_PLAN_CONFIG=/state/plan.json` in the runtime env file.
4. Run `plan provision UUID`. It starts the Free plan.
5. Recreate the server with `up -d --force-recreate server`.

`plan provision` refuses a database that already has publications.

**Settable limits and ranges** (`ee/services/share/src/store/limits.rs`):

| Name | Allowed values | Note |
|---|---|---|
| `max_expiry_secs` | 3 600 / 86 400 / 604 800 / 2 592 000 (1 hour / 1 day / 7 days / 30 days) | Admin can only lower; must match an offered choice |
| `max_share_bytes` | 1 – 106 954 752 (102 MiB) | Ciphertext bytes |
| `max_wrong_attempts` | 1 – 100 | Wrong passwords before share locks |
| `public_requests_per_minute` | 1 – 100 000 | Per IPv4 address or IPv6 /64 |

Limits not in this table (`max_uncommitted_shares`, `max_uncommitted_bytes`) are build-time only and cannot be changed at runtime.

**Token-reuse revocations are automatic.** A used refresh token that returns after the 30-second grace window or after its successor was already used revokes the whole device and records a `token_reuse` audit event. Investigate the audit before re-enrolling.

**Offboarding.** A sender can be linked to an Auth user (sender management, `--sender-management-config`).
Disabling the person in Auth does not disable the Share sender. When a person leaves the firm or loses the right to send, the operator must act in Share on the same day:

1. Find the sender with `sender list`.
2. Run `sender disable SENDER_ID`. This refuses every device of that sender at once. With sender management, an administrator can do this from **People** in the browser.
3. Confirm with `sender list` that the sender shows `disabled_at`. The devices keep `revoked_at` empty; the sender's state refuses them.
4. Export `events --sender SENDER_ID` if the firm keeps an offboarding record.

For a lost or replaced device only, use `revoke-device DEVICE_ID` and enrol the new device. Shares the person already sent stay open to recipients until they expire; there is no admin purge command (§11).

**Audit event kinds:** `enrolled`, `refreshed`, `device_revoked`, `token_reuse`, `share_created`, `share_committed`, `share_claimed`, `share_completed`, `share_deleted`, `share_expired`, `share_locked`, `enrolment_code_issued`, `sender_disabled`, `sender_enabled`.

## 6. The sweeper and retention

The sweeper runs **every 60 seconds** as a tokio task inside the service (`http.rs: SWEEP_EVERY`). Each pass:

1. Reloads firm limits from the `settings` table (`reload_limits`).
2. Purges `uploading` shares older than **1 hour** (reason `uncommitted`).
3. Marks expired `ready` shares `expired` and purges their ciphertext — unless a **live claim** exists (the sweeper never touches a share with a live claim).
4. Marks `claimed` shares whose claim window ended without `complete` as `consumed` and purges ciphertext (reason `claim_window`).
5. Deletes expired claim tokens and refresh-token grace-window material.
6. Deletes audit rows past firm retention: rows not tied to a share once older than the cutoff; share-linked rows once the share's expiry is older than the cutoff. **Tombstones are never deleted.**
7. Removes orphaned blob folders (`remove_orphans`).

Public access enforces expiry immediately. Physical ciphertext cleanup follows the sweep schedule, except where a live claim must finish. A `sweep failed` error line means a pass aborted; check the log, then the database.

## 7. Backups (stopped-service, consistent)

**Capture as one consistent set from the same instant:**

- `share.sqlite`, `share.sqlite-wal`, `share.sqlite-shm`
- the entire blob directory (`/state/blobs/`)

**Procedure:**

1. Stop the backend and block traffic at the proxy:
   ```sh
   docker compose --env-file /absolute/runtime/runtime.env -f deploy/share/compose.yaml stop proxy
   docker compose --env-file /absolute/runtime/runtime.env -f deploy/share/compose.yaml stop server
   ```
2. While stopped, copy the set to the backup destination:
   ```sh
   sudo sh -c 'umask 077; tar --numeric-owner -C /absolute/runtime/state -cpf /absolute/backups/share-YYYYMMDDTHHMMSSZ.tar .'
   ```
3. Keep the archive immutable. Extract a separate offline working copy with numeric owners preserved. Open that copy writable as UID 10001 with Python `sqlite3` in the QA tool image (see the rehearsal script); WAL recovery can create sidecars. `PRAGMA integrity_check` must return `ok`; record `PRAGMA user_version`. The slim runtime has no SQLite CLI.
4. Restart the service and unblock traffic.

Record with each backup: UTC timestamp, the database's maximum audit `event id`, and (if taken) the audit export file. Keep backups outside Git, access-controlled; they contain ciphertext, token hashes and claim IPs and inherit the firm's PIPEDA retention duty.

## 8. Restore (offline)

**Read this before you restore.** Restoring a stale snapshot can resurrect:

- a consumed or expired read-once share back to `ready` with live ciphertext
- a tombstoned share ID un-tombstoned
- a revoked device or disabled sender back in good standing
- rolled-back expiry clocks and wrong-attempt counters

There is **no admin command to undo any of this after the fact.** Do not hand-edit the database.

**Rule: restore offline, traffic blocked at the proxy; keep it blocked until the restore is proven clean.**

1. Stop the service and block traffic (§7 step 1). Extract into a new empty working directory, preserving the original archive:
   ```sh
   sudo install -d -m 0700 -o 10001 -g 10001 /absolute/runtime/restored-state
   sudo tar --numeric-owner -C /absolute/runtime/restored-state -xpf /absolute/backups/share-YYYYMMDDTHHMMSSZ.tar
   sudo chown 10001:10001 /absolute/runtime/restored-state
   sudo chmod 0700 /absolute/runtime/restored-state
   ```
   Run the offline writable-copy integrity/schema check from §7. Point `SHARE_STATE_DIR` at this working copy only after the checks pass. Retain the previous state separately for investigation; never merge blob directories from different snapshots.
2. Reconcile against the backup record (audit export and max event id):
   - **No post-backup operations:** unblock traffic.
   - **Only reconcilable changes lost** (revocations, limit changes shown in the audit): re-apply with `revoke-device` / `sender disable` / `limits set`, verify with `devices` and `limits show`, then unblock.
   - **Anything else lost** (consumed/expired/locked shares, new tombstones, new enrolments): do **not** re-open traffic on the old origin. Keep the old origin unavailable and establish a fresh origin with fresh empty state and fresh enrolments.
3. Restart the service only after reconciliation is confirmed.

A restored database written by a newer build causes the service to refuse to start (`database version N is newer than this service`) — that is the safety net working.

If no audit export or event-id record was kept with the backup, treat the restore as unreconcilable and use the fresh-origin path.

## 9. Bundle upgrades and rollback

The service binary and viewer are mounted read-only at `/opt/share` via `${SHARE_BUNDLE_DIR}`. The state volume is separate and is never touched by an upgrade.

**Upgrade:**

1. Place the new bundle at its versioned path. Verify:
   ```sh
   sha256sum -c manifest.sha256
   ```
   Must pass for `bin/share-server`, `viewer/viewer.js`, `viewer/viewer_bg.wasm`. The service checks that viewer files exist; the operator must verify the matching JS/WASM pair and manifest. SHA256 proves integrity against the supplied manifest, not release authenticity.
2. Rehearse the exact version in QA first (§10), then update `SHARE_BUNDLE_DIR` in the env file and restart:
   ```sh
   docker compose --env-file /absolute/runtime/runtime.env -f deploy/share/compose.yaml up -d --force-recreate server
   ```
3. Verify: start-up log reaches `listening on <addr>` with no `database version … newer` error; viewer page loads over HTTPS; a synthetic sender round trip passes. A round trip needs a [plan](#52-set-up-a-plan-before-the-first-publication).

**Schema and rollback.** Database schema version is in `PRAGMA user_version` (currently 8: 1 = core tables; 2 = recipient claims and firm settings; 3 = Share installation, sender Auth links and code invalidation; 4 = plan; 5 = publication usage; 6 = Auth device behind a staff publish; 7 = synthetic verification identities; 8 = per-module licence grants). Migrations only move forward:

- A build that finds a database newer than it supports logs `database version N is newer than this service` and refuses to start (admin commands too). Rollback against a migrated database fails safe — service down, never corruption.
- **Rollback is supported only for a build/schema pair that was rehearsed.** If the rollback target predates the current schema version, use the offline restore of §8 on the pre-upgrade backup.

**Rollback steps (rehearsed pair only):** stop the service, revert `SHARE_BUNDLE_DIR` to the previous bundle, restart, verify as above.

## 10. QA rehearsals and fixture provenance

Every rehearsal uses **synthetic fixtures only** — content produced by `deploy/share/https_probe.py` or the repository's test scripts, never client documents or real credentials.

Record per rehearsal: date, script/command that produced the fixtures, repository commit, bundle version, schema version. QA TLS uses `tls internal` inside isolated QA containers (`Caddyfile.test`) only. No rehearsal result constitutes production deployment proof.

## 11. Deliberate gaps

- No admin purge, force-consume, unlock or un-delete command exists; none may be improvised. The only state repair paths are §8 reconciliation and fresh-origin.
- No live storage migration beyond the forward-only schema migrations of §9.
- No RTO/RPO targets are promised here; the firm sets and rehearses them.
- `share-cli` (the client tool) is in the bundle for QA use; operators use `share-server admin` for all server administration.

## 12. Deployment preparation and rehearsal

Reserve host/container UIDs 10001 (server) and 10002 (proxy). Create the state directory owned by 10001:10001 with mode 0700; the server entrypoint uses umask 077. Create proxy `data` and `config` directories owned by 10002:10002 with mode 0700. Keep runtime environment files mode 0600. Back up proxy TLS state separately as sensitive key material.

Use immutable versioned bundle directories. Copy `example.env` outside Git, set absolute paths and an unused private subnet, and validate with `docker compose --env-file /absolute/runtime/runtime.env -f deploy/share/compose.yaml config --quiet`. Production requires an owned hostname, correct public DNS and explicit host ports 80/443 with `Caddyfile`. The loopback 18080/18443 mappings are for QA; `https://share.test` resolves inside the disposable QA network only. Monitor TLS and availability with controlled probes because proxy request/error logging is discarded.

**Warning:** The rehearsal script is out of date. It calls `enrol` without `--secret-fd`, and it uses schema 6 as a future schema. Expect it to fail. This was found by reading the code; the script was not run.

Run the isolated rehearsal from the checkout:

```sh
python3 scripts/test-share-deployment.py \
  --bin-dir /absolute/current/release \
  --viewer-dir /absolute/matching/viewer-assets \
  --rollback-server /absolute/rehearsed/historical/share-server \
  --runtime-dir /absolute/new-private-runtime
```

The runtime directory must not exist. Docker Compose and internet access for the disposable QA image are required. The harness trusts its private CA only inside QA, verifies TLS without bypass flags, retains synthetic evidence and stops its containers. Recipient `share-cli open --out DIR` requires an existing output directory. Review `results.json`, screenshot and corresponding accessibility tree together.

A fresh-origin recovery means a new hostname and empty state with new enrolments; keep the old origin unavailable. The exact historical schema-2 server used in QA is a test fixture, not an approved production rollback release. Rehearse each intended production pair independently. Physical-phone testing, human screen-reader qualification and MCP remain deliberately deferred; Windows work remains stopped.
