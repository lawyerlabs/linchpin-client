# LinchpinShare — technical specification

**Status:** Draft for owner review. Tracking issue: #138. The owner confirmed the intent on 2026-12-13. This spec does not approve merging, deployment, live credentials or use with client documents.

**Note (2026-12-26):** The native Share app (`apps/share`) is removed
([ADR 0028](../../docs/adr/linchpin/0028-browser-only-staff-app.md)). Staff share in the
browser application. Passages about `apps/share` are history.

**Name:** LinchpinShare, shown to users as "LinchpinShare" in the style of `LinchpinDocs` (`crates/identity`). Code names stay `share-*`. Before release, run the `standards/naming.md` rule 4 check on the name and record it. Do not use "Enclosed" or "Send".

## 1. Summary

LinchpinShare lets a lawyer send a note and files to an outside client through an end-to-end encrypted link. The sender sets an expiry, can make the link work for one read only, and can add a password. The server stores ciphertext only. The client opens the link in any browser, including a phone, and needs no account or install.

LinchpinShare is the third shared Linchpin workflow, after Sign and AI rewrite (workflow scaffold (internal), ADR 0007 (internal)). It uses Sign's structure: a server, a host-neutral workflow core, a trusted bridge, and hosts.

## 2. Scope

### 2.1 First release

- A Rust service, one deployment per firm, used by many senders at that firm.
- Device enrolment with single-use admin codes and rotating per-device credentials.
- A host-neutral workflow crate, a trusted bridge crate, a native Share app, and a CLI.
- An accessible HTML recipient viewer with one small Rust WebAssembly module.
- A read receipt for the sender: "opened at <time>".

### 2.2 Out of scope for the first release

- "Share securely" docks in PDF, Docs and Print (phase 2), and Share inside Sign.
- Firm-package composition of Share (ADR 0007).
- SSO and Entra ID. The server does not send email.
- Many firms on one service.
- Wire compatibility with Enclosed.
- An egui WebAssembly viewer. Browser previews of files.
- Upload through MCP (see §9.3).

### 2.3 Success

1. A sender on macOS or Windows enrols a device with an admin code.
2. The sender attaches files (up to 100 MiB in total) and a note. The sender sets an expiry, "delete after first read", and optionally a password.
3. The sender reviews the snapshot, uploads it, and copies the link into their own email.
4. The client opens the link on a phone, enters the password if one is set, and downloads the files.
5. After that, the link shows "This message is no longer available".
6. The sender's share list shows "Opened at <time>".

## 3. Clean-room sources

Behaviour comes only from these public sources. Implementers MUST NOT read Enclosed's source code (`packages/*/src`).

| Source | Use |
|---|---|
| Enclosed README and `docs.enclosed.cc` "How it works" | Product behaviour: random base key in the URL fragment, password-derived master key, expiry, deletion after reading |
| NIST SP 800-38D | AES-GCM |
| RFC 5869 | HKDF-SHA256 |
| RFC 9106 | Argon2id and its parameter choices |
| Hoang, Reyhanitabar, Rogaway, Vizár, "Online Authenticated-Encryption and its Nonce-Reuse Misuse-Resistance" (CRYPTO 2015) | The STREAM construction for chunked encryption |
| RFC 4648 §5 | base64url without padding |
| Unicode UAX #15 | NFC normalisation of passwords |
| Linchpin Sign (hosted signing adapter, legacy shared Sign workflow, PDF `remote_sign`) | Our own structure and safety patterns |

Cite the relevant source in each crate's module docs.

## 4. Architecture

```text
 Sender device                                        Firm deployment                 Recipient browser
 ┌──────────────────────────────┐                   ┌──────────────────────┐        ┌───────────────────────┐
 │ apps/share (Craft UI)        │                   │ ee/services/share       │        │ HTML viewer page      │
 │ apps/share-cli (CLI, MCP)    │                   │  sender API (auth)   │ <───── │  + share-viewer WASM  │
 │        │                     │  HTTPS, device    │  public surface      │ HTTPS  │    (share-workflow    │
 │ crates/share-client (bridge) │ ───────────────►  │  SQLite + blob dir   │        │     crypto)           │
 │ crates/share-workflow (core) │  credentials      └──────────────────────┘        └───────────────────────┘
 └──────────────────────────────┘
```

| Layer | Path | Owns | Must not |
|---|---|---|---|
| Workflow core | `crates/share-workflow` | Key schedule, envelope format, STREAM encryption, wire types, strict response validation, the compose → review → upload → link state machine | Do IO, hold credentials, or make policy decisions. It MUST compile to `wasm32-unknown-unknown`, because the viewer uses it. |
| Bridge | `crates/share-client` | Encryption of the reviewed snapshot, HTTP transport, device enrolment, token rotation, the owner-only credential file | Accept file paths from untrusted callers, or log content, keys or tokens |
| Service | `ee/services/share` | Ciphertext storage, sender authentication, enrolment, limits, expiry, atomic claims, audit events, the recipient viewer's static files | See plaintext, keys or passwords. Trust values that a client says without checking them. |
| Viewer | `ee/services/share/viewer` | The browser module that decrypts in the recipient's browser | Use `innerHTML`, third-party scripts or storage APIs |
| Host | `apps/share` (first release). PDF, Docs and Print docks in phase 2. | Launch, focus, accessibility, the immutable snapshot, consent, stale-result handling | Pass keys to anything outside the bridge |
| CLI | `apps/share-cli` | Enrol, create, list, delete, open, and `mcp` | Start MCP without both automation roots (AGENTS.md rule 18) |
| Contract | `linchpin/contracts/firm-apps/workflows/share-v1.md` | The wire format, endpoints and error codes | — |

All Rust crates join the root Cargo workspace. Add `ee/services/share` and `ee/services/share/viewer` as members. `cargo xtask layers` must still pass: nothing below the apps depends on egui.

**Sequencing:** `apps/share` uses the Craft pins and theme from `feat/linchpin-ui-foundation` (ADR 0009). That branch and Sign PR #134 must land on `dev` before `apps/share` can merge. The core, the bridge, the service, the viewer and the CLI do not depend on them.

## 5. Cryptography

### 5.1 Identifiers and keys

| Name | Definition |
|---|---|
| `share_id` | 16 random bytes from the client. Encoded as base64url (22 characters). |
| `K_b` (base key) | 32 random bytes from the client (`getrandom`). It exists only in the link fragment and in memory. |
| `pw` | The optional password, normalised to NFC, then encoded as UTF-8 |
| `salt` | 16 random bytes, only when a password is set |
| `P` | `Argon2id(pw, salt, t=3, m=65536 KiB, p=4, out=32)`. This is RFC 9106 §4, second recommended option. |
| `IKM` | `K_b ‖ P` with a password; `K_b` without one |
| `PRK` | `HKDF-Extract(salt = share_id, IKM)` |
| `L` (link proof) | `HKDF-Expand(HKDF-Extract(share_id, K_b), "lp-share/v1 link-proof", 32)` |
| `V` (open proof) | `HKDF-Expand(PRK, "lp-share/v1 open-proof", 32)` |
| `K_i` (object key) | `HKDF-Expand(PRK, "lp-share/v1 object" ‖ u32be(i), 32)` |

- `L` does not depend on the password. It proves that the caller has the whole link, not only the ID.
- `V` depends on the password. It proves that the caller knows the password, and the server can limit attempts.
- The server stores `SHA-256(L)` and `SHA-256(V)` only. Both proofs come from a 256-bit key, so the server cannot brute-force the password from them without `K_b`.
- Each object has its own key, so nonces never repeat across objects.
- Argon2 `p=4` gives the same output when it runs single-threaded in a browser. Measure the time on a low-end phone (gate G4).
- Zeroise `K_b`, `P`, `PRK` and `K_i` after use (`zeroize`).
- The password must not be empty. The client normalises it to NFC and does not trim it. The viewer warns that phone keyboards can add smart quotes or a trailing space.

### 5.2 Objects and chunked encryption

A share holds objects in order:

- **Object 0, the manifest:** JSON `{"note": "…", "files": [{"name", "size", "media_type", "sha256"}]}`. File names and the note are inside the ciphertext. The server never learns them.
- **Objects 1..n:** one for each file, in manifest order.

Encrypt each object with AES-256-GCM in the STREAM construction:

- Plaintext chunk size: 64 KiB. The **last chunk** is the final non-empty chunk, so an object whose length is an exact multiple of 64 KiB ends with a full chunk that carries the last-chunk flag. Only an empty object uses one empty chunk.
- Ciphertext length of an object with plaintext length `n`: `n + 16 × max(1, ⌈n / 65536⌉)`. Clients and the service reject any other length.
- Nonce (96 bits): a 7-byte zero prefix ‖ a 32-bit big-endian chunk counter ‖ a 1-byte last-chunk flag (`0x01` on the last chunk, else `0x00`). A zero prefix is safe because each `K_i` is used for one object only.
- Associated data: `"lp-share/v1" ‖ share_id ‖ u32be(i)`. This stops an attacker from swapping objects between shares or reordering them.
- Each chunk adds a 16-byte tag. A missing last chunk, or a truncated object, fails decryption.

Use a RustCrypto STREAM implementation only if it matches this nonce layout and last-chunk rule exactly, and pin that crate. Recent `aead` versions moved STREAM out of `aead` itself. If no pinned crate matches, implement STREAM in `share-workflow`, following the paper. Either way, commit our own test vectors that include the 0, 1, 65535, 65536 and 65537-byte boundaries.

The manifest's `media_type` is advisory only. It never sets a content type for rendering (§10.3).

### 5.3 Link format

```text
https://<public-host>/s/<share_id>#1.<base64url(K_b)>
```

`1` is the envelope version. Browsers do not send the fragment to the server. But anything that handles the **whole link** sees the key: email systems that rewrite links (such as Microsoft Safe Links, which wraps the full URL, fragment included), mail archives, forwarded copies and browser history. Without a password, those systems can read the content (§11).

### 5.4 Public header

The server stores this JSON next to the ciphertext and returns it to a caller that presents `L`:

```json
{"v": 1, "chunk": 65536, "kdf": null, "objects": [{"i": 0, "size": 1234}, {"i": 1, "size": 5678}]}
```

With a password, `kdf` is `{"alg": "argon2id", "t": 3, "m": 65536, "p": 4, "salt": "<base64url>"}`.

The client validates the header **before it allocates anything from it**:

- `v` is `1` and `chunk` is exactly `65536`.
- `kdf` is `null` or exactly one of the allowed parameter sets. Set **v1-A** is `t=3, m=65536, p=4`. Set **v1-B** (`t=4, m=32768, p=4`) is allowed only if gate G4 adopts it. Any other value, higher or lower, is rejected. That stops a server from forcing weaker settings or exhausting a phone's memory.
- After decrypting object 0, the object count equals `1 + files.len()`, and each object's ciphertext length matches the formula in §5.2 for the manifest's `size`. A server cannot drop or truncate files.
- Optional hardening: include `SHA-256(canonical header)` in the associated data of object 0.

## 6. Service

### 6.1 Stack

- `axum` on `tokio`. The service enforces body limits and idle timeouts in its own handlers, so every refusal is a share-v1 JSON error; it does not use `tower-http`.
- `rusqlite` with bundled SQLite for metadata. Ciphertext objects go in a blob directory, one file per object part.
- TLS ends at the firm's reverse proxy. The service refuses to start unless `--public-url` uses `https://`. The one exception is a literal loopback address for tests.
- `rustls` with the `ring` provider for any outbound TLS. Do not use `aws-lc-rs`: its licence expression includes `OpenSSL`, which is not on `standards/licences.md`.

### 6.2 Two surfaces

| Surface | Callers | Auth | Endpoints |
|---|---|---|---|
| Sender API, `/api/v1/…` | Enrolled devices | `Authorization: Bearer <access token>` | Enrolment, refresh, create, upload, commit, list, delete |
| Public surface | Anyone with a link | The proofs `L` and `V`, and a claim token | Viewer page and assets, info, claim, object download, complete |

Rate-limit the public surface by client IP: by default 120 requests a minute for each IPv4 address or IPv6 /64. A second limit, 16 times larger, applies to each IPv4 /24 and IPv6 /48, so one address block cannot fill the limiter's table and lock out other clients. A deployment MAY serve each surface on its own listener.

### 6.3 Sender API

| Method and path | Purpose |
|---|---|
| `POST /api/v1/devices/enrol` | `{code, device_name}` → `{device_id, access_token, refresh_token, access_expires_at}` |
| `POST /api/v1/devices/refresh` | `{refresh_token}` → a new token pair (see §7) |
| `POST /api/v1/shares` | Create an uncommitted share: `{share_id, idempotency_key, header, link_proof, open_proof, expires_in_secs, read_once}` |
| `PUT /api/v1/shares/{id}/objects/{i}/parts/{p}` | Upload one part of an object (rules below) |
| `POST /api/v1/shares/{id}/commit` | `{idempotency_key}`. Checks that every object is complete and has its declared size, then makes the share readable. |
| `GET /api/v1/shares` | The caller's own shares: ID, created, expiry, read-once, size, state, and the newest 50 opens with their time and IP. No content. |
| `DELETE /api/v1/shares/{id}` | Deletes the caller's own share and its ciphertext |

Idempotency:
- Create again with the same `share_id`, the same key and an identical body → the service returns the existing share.
- The same `share_id` with any difference → `conflict`.
- Commit is idempotent too.
- The service purges uncommitted shares after 1 hour.
- A part holds at most 127 whole ciphertext chunks (127 × 65,552 bytes, just under 8 MiB). Only the last part of an object may be shorter.
- Parts are write-once. A second PUT of the same part, or any PUT after commit, returns `conflict`.
- Each device may hold at most 3 uncommitted shares and 300 MiB of uncommitted parts. An extra create or part returns `rate_limited`. Commit or delete an uncommitted share to make room.
- The service keeps a tombstone for each purged `share_id` for good; audit retention does not remove it. A purged ID can never be created again.

### 6.4 Public surface

| Method and path | Purpose |
|---|---|
| `GET /s/{id}` | The viewer page. It reads nothing from storage and changes nothing, so link scanners do no harm. |
| `GET /assets/…` | The viewer's static files |
| `POST /v1/shares/{id}/info` | `{link_proof}` → `{header, expires_at, read_once, has_password}`. Does not consume the share. |
| `POST /v1/shares/{id}/claim` | `{link_proof, open_proof}` → `{claim_token, claim_expires_at}`. See §6.5. |
| `GET /v1/shares/{id}/objects/{i}` | `Authorization: Claim <token>`. Streams the ciphertext and supports `Range`. |
| `POST /v1/shares/{id}/complete` | `Authorization: Claim <token>`. Records completion. For a read-once share, it purges the ciphertext. |

For a missing, expired, consumed or locked share, both `info` and `claim` return `not_available`, with no difference between those cases. A wrong `link_proof` returns `not_available` too, and does **not** count as a password attempt. So someone who knows only the share ID (from a proxy log or the visible part of a link) learns nothing and cannot lock the share. Compare proof hashes in constant time (`subtle`), and keep response times the same for unknown IDs and wrong proofs.

### 6.5 Share states, claims and read-once

```text
uploading ──commit──► ready ──claim (read-once)──► claimed ──complete or window ends──► consumed
                        │  ╲──10 wrong passwords──► locked
                        └──expires_at──► expired          (consumed, locked, expired: ciphertext purged, tombstone kept)
```

- **Claim** checks `L` first, then `V`. It is one atomic SQL statement. For a read-once share: `UPDATE shares SET state = 'claimed', claim_expires_at = … WHERE id = ? AND state = 'ready' AND expires_at > now RETURNING …`. Only one caller can win it.
- **Reusable shares** never leave `ready` on a claim. Each claim issues its own token and records an open event.
- **Claim window:** a claim token lasts 15 minutes. A claim made before `expires_at` stays valid for its full window, even past `expires_at`. The service checks the claim's expiry on every object request.
- **Sweeper:** it never purges a share that has a live claim. It purges a read-once share when its claim window ends without `complete`.
- If a read-once download fails part-way, the recipient can retry with the same claim token until the window ends. After that the message is gone, and the sender must send a new one. The viewer says so.
- **Wrong password:** a correct `L` with a wrong `V` returns `wrong_proof` with `attempts_remaining`. The counter is one atomic statement (`UPDATE … SET wrong_attempts = wrong_attempts + 1 … RETURNING`), so parallel guesses cannot exceed the limit. After 10, the share moves to `locked`. The service purges the ciphertext and records `share_locked`. The sender sees "Locked after wrong passwords" in the share list and can send a new share.

### 6.6 Limits and defaults

| Limit | Default | Admin can change |
|---|---|---|
| Total plaintext per share | 100 MiB | Lower only |
| Files per share | 20 | Yes |
| Note size | 1 MiB | Yes |
| Expiry choices | 1 hour, 1 day, 7 days (default), 30 days | Maximum only |
| Read-once | On by default | — |
| Password for read-once shares | On by default, generated (§9.4) | — |
| Wrong password attempts | 10 | Yes |
| Uncommitted share lifetime | 1 hour | — |
| Audit retention after expiry | 1 year | Yes. The firm sets it (§6.11). |

A sweeper task runs every minute. It purges expired ciphertext and uncommitted shares. It keeps audit rows until the firm's retention ends.

### 6.7 Data model

| Table | Columns (main) |
|---|---|
| `senders` | id, display_name, email, created_at, disabled_at |
| `enrol_codes` | sha256(code), sender_id, expires_at, used_at |
| `devices` | id, sender_id, name, created_at, revoked_at, revoke_reason |
| `tokens` | sha256(token), device_id, kind (access or refresh), family_id, family_expires_at, expires_at, used_at, successor_sha256, successor_sealed (grace window only) |
| `shares` | id, sender_id, device_id, idempotency_key, header_json, sha256(L), sha256(V), read_once, state, created_at, expires_at, claim_expires_at, wrong_attempts, total_size |
| `tombstones` | share_id, purged_at |
| `share_objects` | share_id, index, declared_size, received_size |
| `events` | id, at, kind, sender_id, device_id, share_id, client_ip (claim and completion events only), detail_json (no content, no file names) |

Event kinds: `enrolled`, `refreshed`, `device_revoked`, `token_reuse`, `share_created`, `share_committed`, `share_claimed`, `share_completed`, `share_deleted`, `share_expired`, `share_locked`.

### 6.8 Errors

Errors use `{"error": "<code>"}`, the same pattern as the hosted signing adapter:

| Code | HTTP | Meaning |
|---|---|---|
| `invalid_request` | 400 | Bad JSON, unknown fields, duplicate keys, or a value out of range |
| `unauthorized` | 401 | Missing, expired or unknown token |
| `device_revoked` | 401 | The device was revoked. The client must enrol again. |
| `forbidden` | 403 | Not the caller's share |
| `wrong_proof` | 403 | Wrong password. Returned with `attempts_remaining`. |
| `not_found` | 404 | Unknown route |
| `not_available` | 404 | The share is missing, expired, consumed or locked |
| `conflict` | 409 | The share ID is taken, or the idempotency key does not match |
| `too_large` | 413 | A limit in §6.6 was exceeded |
| `rate_limited` | 429 | Too many requests, or a limit on uncommitted shares (§6.3) |
| `service_unavailable` | 503 | Storage or another dependency failed. Nothing changed. |

Parse JSON strictly. Reject unknown fields (`deny_unknown_fields`) and duplicate keys. `serde_json` accepts duplicate keys by default, so add a check that rejects them.

### 6.9 Logging and privacy

- Recipient IP addresses go only into audit events (§6.7, §6.11), never into access or error logs.
- The service takes the client IP from `X-Forwarded-For` only when the connection comes from a proxy address listed in `--trusted-proxy`. It reads the header **from the right**, skips addresses of trusted proxies, and uses the first address that is not a trusted proxy. Otherwise it uses the socket address. This stops callers from forging the IP that goes into the audit.
- Rate limits group IPv6 addresses by /64, and limit each IPv4 /24 and IPv6 /48 as a block.
- Never log bodies, proofs, tokens, codes, share IDs together with any fragment, or file names. The service never sees fragments or file names, but it must never log `Referer` headers or full URLs either.
- Access logs record the route template, status, duration and size, not the share ID.
- **Every** public response (pages, assets and JSON) sets `Cache-Control: no-store`, `Referrer-Policy: no-referrer`, `X-Content-Type-Options: nosniff`, `Cross-Origin-Opener-Policy: same-origin`, and this CSP: `default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; style-src 'self'; img-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'`. Add `require-trusted-types-for 'script'` if the generated glue allows it.
- The service sends no CORS headers. The deployment guide requires HSTS at the proxy.

### 6.10 Admin CLI

The service binary has headless admin subcommands. They work directly on the database on the server host:

- `share-server admin sender add --name … --email …`
- `share-server admin enrol --sender <id>`: prints a single-use code. It is 128 bits, shown as grouped base32, and expires in 15 minutes.
- `share-server admin devices [--sender <id>]`, `admin revoke-device <id>`, `admin sender disable <id>`
- `share-server admin events [--since …] [--sender <id>] [--format jsonl|csv]`: exports the firm's audit
- `share-server admin retention set <days>`
- `share-server admin limits show|set NAME VALUE`: the limits of §6.6 the firm can change; a running service applies a change at its next sweep, within a minute

### 6.11 Audit ownership

The audit belongs to the **firm**, not to the service operator and not to the sender's device.

- The service keeps every event in §6.7 for the firm's retention period, then deletes it.
- Read receipts record the **time and IP address** of each claim and completion.
- A sender sees the events for their own shares through `GET /api/v1/shares`.
- The firm admin sees and exports all events with `admin events`.
- An IP address is personal information under PIPEDA. The viewer tells the recipient before they open the message (§10.1). Firm backups of the database inherit the same retention duty.

## 7. Device credentials

1. An admin runs `admin enrol` and gives the code to the sender over a channel the firm trusts.
2. The client sends the code to `POST /api/v1/devices/enrol`. The service marks the code used in the same transaction. A code works once, and only before it expires.
3. The service returns an access token (15 minutes) and a refresh token (30 days, sliding). The token family also has an **absolute lifetime of 90 days**; after that the device must enrol again. Both tokens are 256-bit random values. The service stores only their SHA-256 hashes.
4. On refresh, the service marks the old refresh token used and issues a new pair in the same family.
5. **Grace window:** for 30 seconds after a refresh, if the old refresh token comes back and its successor has not been used yet, the service returns the **same successor pair**. A lost response or two processes refreshing at once therefore do not revoke the device. The service stores tokens only as hashes, so to return the same pair it keeps the successor pair for the grace window **encrypted under a key derived from the old refresh token** (HKDF-SHA256, then AES-256-GCM), and deletes it when the window ends. Only a caller holding the old token can recover it.
6. **Reuse detection:** after the grace window, or once the successor has been used, a used refresh token that comes back makes the service revoke the whole device and record `token_reuse`. The real device must then enrol again.
7. **Every** authenticated request checks that the device is not revoked and the sender is not disabled, in the same query as the token lookup.
8. The bridge takes an exclusive file lock across processes around each refresh, because `apps/share` and `share-cli` share one credential file.
9. The bridge stores the credentials in an owner-only file in the settings folder: mode `0600` on Unix. On Windows, create the file with a user-only ACL in one step, not create-then-restrict. Reuse the owner-only token file reader that PDF's `remote_sign::transport` uses, if it fits. Verify which crate provides it. Optional hardening: the macOS Keychain or Windows DPAPI.

A later phase replaces step 1 and step 2 with the Entra ID device-code flow. The other steps do not change.

## 8. Workflow core and bridge

### 8.1 State machine (`share-workflow`)

```text
Composing ──review()──► Reviewed ──upload()──► Uploading ──commit ok──► Ready(link)
    ▲                       │                     │
    └──── any edit ─────────┘                     └── error ──► Failed (retry is safe: same share_id and key)
```

- **Composing:** the note, the file list and the options. Nothing has left the device.
- **Reviewed:** an immutable snapshot. The bridge reads each file's bytes once, computes SHA-256, and keeps the bytes in memory. The UI shows the exact names, sizes and digests, and the options. **Any edit returns to Composing and clears the review.** This is Sign's review rule.
- **Uploading:** the bridge makes the keys, encrypts from the snapshot bytes (never from the file paths again), creates the share, and uploads the parts. The UI shows progress.
- **Failed:** a retry uses the same `share_id`, idempotency key and keys. The service's idempotency stops duplicates.
- **Ready:** the bridge builds the link and shows it once. The link exists only in memory.

If the app closes before the sender copies the link, the link is lost. The share then appears in the sender's list with no link, and the sender can delete it. The first release does not store keys on disk.

The first release does not save plaintext drafts to disk. Closing the window with an unsent share asks for confirmation.

### 8.2 Bridge API (`share-client`)

- `enrol(server_url, code, device_name)`, `status()`, `forget_device()`
- `upload(reviewed: &Reviewed, progress: impl FnMut(Progress)) -> Result<Link>`
- `list() -> Vec<ShareSummary>`, `delete(id)`
- `open(link, password: Option<Secret>, out_dir) -> Result<Opened>`, used by the CLI's recipient mode

Network calls run on a worker thread, never on the UI thread. The bridge uses `ureq` (blocking, `rustls` with `ring`). It validates every response strictly, the same way as Sign's `service_package` checks, and fails closed on anything unexpected.

## 9. Hosts

### 9.1 Share app (`apps/share`)

Structure, following `apps/sign`: a thin `main.rs`, `lib.rs`, `ui.rs` (the Craft shell), `theme.rs`, `composition.rs` (the compose model, no network), and one `tests/it` binary.

Layout, following the shared workspace standard and `DESIGN.md`:

| Region | Contents |
|---|---|
| Left column | Options: expiry, read-once, password (entered twice, with a reminder to send it by another channel) |
| Centre | Note text, the file list with add and remove, then the review summary |
| Right column | My shares: state, expiry, "Opened at <time>", delete |
| Status | Device status, upload progress, errors with recovery actions |

Every action is a registered command, so automation can do everything the UI does (AGENTS.md rule 14):

`share.compose.set_note`, `share.compose.add_file`, `share.compose.remove_file`, `share.options.set`, `share.review`, `share.upload`, `share.copy_link`, `share.list`, `share.delete`, `share.device.enrol`, `share.device.status`, `share.device.forget`.

Accessibility (rule 21): keyboard only with no trap, real egui focus, translated names that start with the visible label, live-region announcements for upload progress, completion and errors, and contrast of 4.5:1 for text and 3:1 for controls. Pair each screenshot with the accessibility tree.

All user-facing text goes through the translation system, in English only (rule 16).

### 9.2 CLI (`apps/share-cli`)

- `share-cli enrol --server <url> --code <code>`
- `share-cli create [--note <text> | --note-file <path>] [--file <path>]... --expires 7d [--read-once | --reusable] [--password-prompt] [--yes]`. Without `--yes`, it shows the review summary and asks for confirmation.
- `share-cli list`, `share-cli delete <id>`
- `share-cli open <link> --out <dir> [--password-prompt]`: recipient mode. Decrypts into `<dir>` and checks each file's SHA-256 against the manifest.

**File names are hostile input.** The manifest comes from whoever made the share, which may be a stolen device or a forged link. `share-workflow` owns one sanitiser, used by the CLI, MCP and the viewer:

- Keep the base name only. Reject names that contain `/`, `\`, `:` or NUL.
- Remove C0 and C1 controls and bidi overrides (U+202A–U+202E, U+2066–U+2069).
- Rename Windows reserved names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`, with or without an extension), and names that end in a dot or space.
- Limit the length to 200 bytes, keeping the extension. Use a fallback name if nothing is left.
- Make duplicate names unique.

Writing: decrypt into a temporary file in the output folder, opened with `create_new`. Rename it to the final name only after the last chunk verifies and the SHA-256 matches. Never overwrite an existing file.

### 9.3 MCP (`share-cli mcp`)

It refuses to start without `--automation-read-root` and `--automation-write-root` (rule 18).

| Tool | First release |
|---|---|
| `share.list`, `share.delete`, `share.device.status` | Supported |
| `share.open` | Supported. Writes only inside the write root. |
| `share.create` | Returns `unavailable`. ADR 0007 says upload through automation must wait for an equivalent authorized review flow. Do not present it as working (rule 15). |

### 9.4 Password default

A password protects two different things:

- **Against scanners:** a scanner that runs scripts stops at the password field. It does not consume a read-once share or use up attempts. This holds even when the password is in the same email as the link.
- **Against email systems:** the mail provider, archives, a compromised mailbox or a forwarded email see the link. Only a password sent by **another channel** (text, phone, agreed in advance) keeps the content private from them.

Behaviour in the app and the CLI:

- For read-once shares, the password is **on by default**. The app generates a readable password of at least 80 bits of entropy (for example, words from a fixed list we write ourselves). The sender may replace it.
- The app shows two separate actions, **Copy link** and **Copy password**, with the hint: "For the most privacy, send the password by text or phone."
- The app does not block a sender who puts both in one email.
- Turning the password off shows a **soft warning** in the options area, not a blocking dialog: "Without a password, email security scanners may open this message before your recipient, and your email provider can read it." The warning is announced through a live region. The sender can continue.
- For reusable shares, the password is off by default, with the same warning text.
- `share-cli create` generates a password unless `--no-password` is given, and prints the same warning to stderr when it is.

## 10. Recipient viewer

### 10.1 Page

- Server-rendered HTML in plain elements: a heading, a short explanation, an **Open message** button, a password field (only when needed), the note, a file list, and download buttons.
- Above the **Open message** button, the page says: "Opening this message records the time and your IP address for the sender." This text goes through translation.
- Without JavaScript or WebAssembly, the page says: "This page needs JavaScript to decrypt the message in your browser." It does not offer a fallback that sends keys to the server.
- Styles come from `DESIGN.md` values as CSS custom properties, with light and dark modes from `prefers-color-scheme`. Target WCAG 2.1 AA, which covers the WCAG 2.0 AA that AODA requires.

### 10.2 Module (`ee/services/share/viewer`)

- A `cdylib` crate that uses `wasm-bindgen` and `web-sys`. Its crypto comes from `share-workflow`.
- No handwritten JavaScript. `wasm-bindgen` generates the JS glue, as in `apps/wordcraft-web` (gate G1, resolved).
- Build it with `scripts/build-share-viewer.sh`. The output goes to a gitignored directory. The service serves it from `--viewer-dir`, and refuses to start the public surface if the files are missing.

### 10.3 Flow

1. The page loads. No storage read and no state change happen.
2. The recipient presses **Open message**. The module reads the fragment into memory and **at once** removes it from the address bar (`history.replaceState`), before any network call. Then it derives `L` and calls `info`.
3. With a password, the page shows the password field. The module runs Argon2id and derives `V`.
4. The module calls `claim` with `L` and `V`, then downloads each object and decrypts it chunk by chunk.
5. The page writes the note as text (`textContent`, never `innerHTML`). It offers each file as a download from a `Blob` of type `application/octet-stream`, never the manifest's `media_type`, with the `download` attribute set to the sanitised name (§9.2). The page never navigates to a `blob:` URL. It checks each file's SHA-256 against the manifest.
6. The module calls `complete`. The page says that the message was deleted from the server, if it was read-once.
Each state change is announced through an `aria-live` region.

## 11. Threat model

| Threat | Mitigation | Remaining risk |
|---|---|---|
| Server or storage compromise (passive) | Server stores only ciphertext and proof hashes | Metadata: sizes, times, IPs, sender identity |
| Server compromise (active) | None in the browser. The CLI and desktop apps run local code, so they are not affected. | The attacker can serve a viewer that takes keys. With a link as well, they can search passwords offline against `SHA-256(V)`. Inherent to web-delivered crypto. State it in user docs. |
| Email systems that rewrite links (Safe Links) | None for the key: the full URL, fragment included, reaches the mail provider | **Without a password, the mail provider can read the content.** Scanners that run scripts and click can open a share without a password, and **consume a read-once share**, so the client then sees "no longer available". The sender list shows the IP of each open, so a scanner open is visible. A password stops both. |
| Simple link scanners and chat previews | `GET /s/{id}` changes nothing. Opening needs a click, a POST and the proof `L`. | — |
| Someone who knows only the share ID | `info` and `claim` need `L`. A wrong `L` returns `not_available` and is not counted. | — |
| Two people race on a read-once link | Atomic SQL claim | — |
| Link intercepted in email | Optional password, sent by another channel. Argon2id plus a 10-attempt limit enforced by the server. | Without a password, the link alone grants access. A link holder can lock a password share with wrong guesses. |
| Hostile manifest (file names, sizes, media types) | Shared sanitiser, size checks, octet-stream downloads (§5.4, §9.2, §10.3) | — |
| Stolen device credential | Short access tokens, refresh rotation with a grace window, reuse revokes the device, 90-day absolute lifetime, per-device upload quotas, admin revocation | A thief can create shares until detection. The audit shows them. |
| Server sends hostile crypto parameters | Exact allowlist of header values (§5.4) | — |
| Firm security controls are bypassed | None | End-to-end encryption hides outbound files from the firm's malware scanning and data-loss controls. The firm must accept this. |
| Recipient's device is compromised | None | Out of scope |
| Key left in history | `history.replaceState` when **Open message** is pressed | History entries already written, browser sync, and the email itself still hold the link |

## 12. Dependencies

New crates. Check each licence against `standards/licences.md` and with `cargo deny`, if configured, at the chosen version.

| Crate | Expected licence | Used by | Already in `Cargo.lock` |
|---|---|---|---|
| `aes-gcm`, `aead` | MIT OR Apache-2.0 | core | No |
| `hkdf` | MIT OR Apache-2.0 | core | No |
| `argon2` | MIT OR Apache-2.0 | core | No |
| `unicode-normalization` | MIT OR Apache-2.0 | core | Yes (0.1.26) |
| `axum`, `http-body-util` | MIT | service | No |
| `futures-util` | MIT OR Apache-2.0 | service (streaming object reads) | Yes |
| `subtle` | BSD-3-Clause | service (constant-time proof compare) | No |
| `tokio` | MIT | service | Yes (1.53.2) |
| `rusqlite` (bundled SQLite) | MIT; SQLite is public domain | service | No |
| `ureq` | MIT OR Apache-2.0 | bridge | Yes (3.5.0) |
| `rustls` with `ring` | Apache-2.0 / ISC / MIT; `ring` is Apache-2.0 AND ISC | bridge | Yes |
| `wasm-bindgen`, `web-sys`, `js-sys` | MIT OR Apache-2.0 | viewer | Yes |

`sha2`, `getrandom`, `zeroize`, `base64`, `serde` and `serde_json` are already workspace dependencies. The service does not use `tower-http` (§6.1) and makes no outbound TLS calls, so it does not use `rustls`. The RustCrypto crates must use the same `digest` generation as the workspace's `sha2 0.11`. Confirm this when choosing versions. `getrandom` needs its WebAssembly feature in the viewer build.

## 13. Testing

Follow AGENTS.md rules 27–32: test behaviour, assert relations, one `tests/it/main.rs` per crate.

| Area | Tests |
|---|---|
| Core | Published vectors for AES-GCM (SP 800-38D / NIST CAVP), HKDF (RFC 5869 Appendix A) and Argon2id (RFC 9106 §5.3). Round trip. A flipped bit, a swapped chunk, a missing last chunk, a swapped object, and a wrong share ID all fail. Header values outside the allowlist (lower or higher) are rejected. Objects dropped by the server are detected. Hostile file names are sanitised (path traversal, reserved names, controls, bidi). |
| Service | One read-once claim wins when many run at once. A GET on `/s/{id}` changes nothing. Wrong proofs with only the ID never lock a share. Parallel wrong passwords cannot exceed the limit. The 11th wrong password gets `not_available`. A forged `X-Forwarded-For` from an untrusted address does not change the recorded IP. A purged share ID cannot be created again. Idempotent create and commit. Expired and uncommitted shares are purged. Concurrent refresh inside the grace window does not revoke the device; reuse after it does. Duplicate JSON keys are rejected. No log line contains a proof, token or share ID. |
| Bridge | A retry after a lost response makes no duplicate. An edit after review clears the review. The upload reads the snapshot bytes, not the file on disk. |
| App | Keyboard path through compose, review, upload and copy link, with screenshots and accessibility trees. A failed upload shows a recovery action. |
| Viewer | Headless browser test of the full flow on loopback. The note shows as text, never as HTML. The fragment is removed after loading. An automated accessibility check, plus a manual screen-reader pass. |
| End to end | CLI create → viewer open → read-once share gone → sender list shows "Opened". Synthetic content only. |

Add hostile inputs (bad headers, truncated objects, oversized parts) to each crate's hostile-input sweep.

## 14. Delivery plan

Each step is its own PR to `dev` and covers one issue (AGENTS.md rule 8).

| Step | Deliverable | Gate |
|---|---|---|
| 1 | `share-v1.md` contract and a row in the workflow scaffold | Owner review |
| 2 | `crates/share-workflow`: crypto, envelope, state machine, vectors | Vectors pass. Builds for `wasm32-unknown-unknown`. |
| 3 | `ee/services/share`: storage, sender API, public surface, admin CLI | Service tests in §13 pass on loopback |
| 4 | `crates/share-client` and `apps/share-cli`, including MCP | CLI end to end on loopback |
| 5 | `ee/services/share/viewer` and the viewer page | G4 phone timing. Accessibility checks. |
| 6 | `apps/share`, after the UI foundation lands | Keyboard and accessibility evidence |
| 7 | Deployment guide: reverse proxy, backups, sweeper, admin tasks | Test deployment with synthetic data, with separate owner approval |

## 15. Gates and open decisions

| ID | Item | Owner decision needed |
|---|---|---|
| G1 | Generated `wasm-bindgen` JS glue under AGENTS.md rule 11 | **Resolved:** allowed. Rule 11 bans handwritten JS only, and `apps/wordcraft-web` ships generated glue the same way. No handwritten `.js`, no inline scripts, glue never committed. State this in the viewer PR. |
| G2 | User-visible name | **Resolved:** LinchpinShare. The naming rule 4 trademark check is still due before release. |
| G3 | Read receipt contents | **Resolved:** time and IP address (§6.9, §6.11, §10.1) |
| G4 | Argon2id time on a low-end phone. If it is over about 3 seconds, lower `m` to 32 MiB with `t=4`, and record the change. | No, unless the target is missed |
| G5 | Audit ownership and retention | **Resolved:** the firm owns the audit. Default 1 year, set by the firm (§6.11). |
| G6 | Phase 2 dock design in PDF and Docs, following the workflow scaffold's host contract | Later |
| G7 | Firm-authorized upload through MCP | Later. Tracked across products in #145. |
| G8 | Password default for read-once shares | **Resolved:** on by default, with a generated password and a soft warning when turned off (§9.4) |
