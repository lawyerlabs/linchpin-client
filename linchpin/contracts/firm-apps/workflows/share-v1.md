# LinchpinShare wire and envelope contract, version 1

**Status:** Proposed with the [LinchpinShare spec](../../../docs/secure-share-spec.md) (#138, PR #149). This is the interface that the workflow core (`crates/share-workflow`), the bridge (`crates/share-client`), the service (`ee/services/share`) and the viewer implement. Where this contract and the spec differ, this contract governs the wire and the envelope, and the spec governs behaviour.

Conventions:

- **b64u** means base64url without padding (RFC 4648 §5).
- `‖` means byte concatenation. `u32be(x)` is a 4-byte big-endian integer.
- Strings in HKDF labels are ASCII bytes, without a terminator.
- All JSON is UTF-8. Receivers reject unknown fields, duplicate keys, and missing required fields.

## 1. Envelope

### 1.1 Identifiers

| Name | Size | Source | Encoding |
|---|---|---|---|
| `share_id` | 16 bytes | Client CSPRNG | b64u, 22 characters |
| `K_b` (base key) | 32 bytes | Client CSPRNG | b64u, 43 characters, in the link fragment only |
| `salt` | 16 bytes | Client CSPRNG, only with a password | b64u in the header |
| `idempotency_key` | 16 bytes | Client CSPRNG | b64u |

### 1.2 Key schedule

```text
P    = Argon2id(password = NFC(pw) as UTF-8, salt, t, m KiB, p, tag length 32)     # only with a password
IKM  = K_b ‖ P        (with a password)
IKM  = K_b            (without a password)
PRK  = HKDF-Extract(salt = share_id, IKM)
LPRK = HKDF-Extract(salt = share_id, K_b)
L    = HKDF-Expand(LPRK, "lp-share/v1 link-proof", 32)
V    = HKDF-Expand(PRK,  "lp-share/v1 open-proof", 32)
K_i  = HKDF-Expand(PRK,  "lp-share/v1 object" ‖ u32be(i), 32)
```

HKDF is HKDF-SHA256 (RFC 5869). Argon2id is version 0x13 (RFC 9106), with no secret and no associated data. The password must not be empty. It is normalised to NFC and not trimmed.

### 1.3 Allowed KDF parameter sets

| Set | `t` | `m` (KiB) | `p` | Status |
|---|---|---|---|---|
| `v1-A` | 3 | 65536 | 4 | Default |
| `v1-B` | 4 | 32768 | 4 | Allowed only after spec gate G4 adopts it |

A receiver accepts exactly these values. Any other value, higher or lower, is invalid.

### 1.4 Objects

Object 0 is the manifest. Objects `1..=n` are the files, in manifest order.

Manifest plaintext (JSON):

```json
{"note": "text, may be empty", "files": [{"name": "letter.pdf", "size": 12345, "media_type": "application/pdf", "sha256": "<64 lowercase hex>"}]}
```

- `note`: at most 1 MiB of UTF-8.
- `files`: at most 20 entries. `size` is the plaintext length in bytes. `sha256` is the SHA-256 of the plaintext file.
- `name` and `media_type` are untrusted. A receiver passes `name` through the sanitiser (§1.7) and never uses `media_type` to render content.

### 1.5 Chunked encryption (STREAM over AES-256-GCM)

For object `i` with plaintext length `n`:

- Split the plaintext into 65,536-byte chunks. The number of chunks is `c = max(1, ⌈n / 65536⌉)`. The last chunk holds the remainder, or 65,536 bytes when `n` is an exact multiple. An empty object has one empty chunk.
- Chunk `j` (0-based) is encrypted with AES-256-GCM under `K_i`, with:
  - nonce = 7 zero bytes ‖ `u32be(j)` ‖ flag, where flag is `0x01` for chunk `c − 1` and `0x00` otherwise;
  - associated data = `"lp-share/v1"` ‖ `share_id` ‖ `u32be(i)`;
  - a 16-byte tag appended to the chunk ciphertext.
- The object ciphertext is the chunk ciphertexts in order. Its length is exactly `n + 16 × c`.
- `c` must be less than 2³². Decryption fails if any chunk fails, if a chunk after the flagged chunk exists, or if the stream ends before a flagged chunk.

### 1.6 Public header

```json
{"v": 1, "chunk": 65536, "kdf": null, "objects": [{"i": 0, "size": 1234}, {"i": 1, "size": 5678}]}
```

- `objects[k].size` is the **ciphertext** length of object `k`. Indexes run from 0 without gaps.
- With a password: `"kdf": {"alg": "argon2id", "t": 3, "m": 65536, "p": 4, "salt": "<b64u>"}`.
- A receiver rejects the header unless `v == 1`, `chunk == 65536`, and `kdf` is `null` or matches an allowed set (§1.3) with a 16-byte salt.
- After decrypting object 0, the receiver checks that the header has exactly `1 + files.len()` objects, and that each file object's ciphertext length equals `size + 16 × max(1, ⌈size / 65536⌉)`.

### 1.7 File-name sanitiser

Every receiver uses this one rule (owned by `share-workflow`):

1. Reject a name that contains `/`, `\`, `:` or U+0000.
2. Remove C0 controls (U+0001–U+001F), DEL and C1 controls (U+007F–U+009F), bidi controls (U+200E, U+200F, U+202A–U+202E, U+2066–U+2069), and invisible characters with no use in names (U+200B zero-width space, U+2060 word joiner, U+FEFF byte-order mark). Keep U+200C and U+200D: Persian, Indic scripts and emoji sequences need them.
3. Trim leading and trailing spaces, then remove trailing dots and spaces.
4. If the stem before the first dot is a Windows reserved name (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`, any case), prefix the name with `_`.
5. If the name is `.`, `..` or empty, use `file`.
6. Limit the name to 200 UTF-8 bytes, keeping the extension (the part after the last dot) when it is 16 bytes or less, and cutting on a character boundary.
7. Make duplicates unique within one share by adding ` (2)`, ` (3)` and so on before the extension.

"Reject" means the receiver uses `file-<index>` for that entry instead.

### 1.8 Link

```text
https://<public-host>/s/<share_id>#1.<b64u(K_b)>
```

A parser accepts only envelope version `1`, a 22-character `share_id` that decodes to 16 bytes, and a 43-character key that decodes to 32 bytes.

## 2. Sender API

Base path `/api/v1`. Every request except `devices/enrol` carries `Authorization: Bearer <access token>`.

| Method and path | Request | Success |
|---|---|---|
| `POST /devices/enrol` | `{"code": "<string>", "device_name": "<1–64 chars>"}` | `201 {"device_id", "access_token", "refresh_token", "access_expires_at"}` |
| `POST /devices/refresh` | `{"refresh_token": "<b64u>"}` | `200 {"access_token", "refresh_token", "access_expires_at"}` |
| `POST /shares` | `{"share_id", "idempotency_key", "header", "link_proof", "open_proof", "expires_in_secs", "read_once"}` | `201 {"share_id", "state": "uploading"}`, or `200` with the same body for an identical repeat |
| `PUT /shares/{id}/objects/{i}/parts/{p}` | Raw bytes, `Content-Type: application/octet-stream` | `204` |
| `POST /shares/{id}/commit` | `{"idempotency_key"}` | `200 {"share_id", "state": "ready", "expires_at"}` |
| `GET /shares` | — | `200 {"shares": [ShareSummary]}` |
| `DELETE /shares/{id}` | — | `204` |

- Tokens are 32 random bytes, b64u (43 characters).
- Times are RFC 3339 UTC with whole seconds and a `Z` suffix, years 1970 to 9999: `2026-12-13T10:00:00Z`. A receiver rejects any other spelling (an offset, a fraction, a lower-case `z`).
- `Authorization` is `Bearer <token>` or `Claim <token>`: the scheme as written here, one space, the token, nothing else.
- `device_name` is 1 to 64 characters. The enrolment `code` is the text the person typed, 1 to 64 characters.
- `link_proof` and `open_proof` are 32 bytes, b64u.
- `expires_in_secs` is one of `3600`, `86400`, `604800`, `2592000`, and not above the firm's maximum.
- Parts: `p` starts at 0. Each part holds whole ciphertext chunks, at most 127 of them. Only the last part of an object may hold fewer than 127. Parts are write-once.
- The header fixes every part's length: an object of `size` ciphertext bytes has `max(1, ⌈size / (127 × 65,552)⌉)` parts, every part is exactly 127 × 65,552 bytes except the last, which holds the rest. A part of any other length is refused: `too_large` when it is longer, `invalid_request` when it is shorter or its object or part does not exist.

`ShareSummary`:

```json
{"share_id": "…", "created_at": "…", "expires_at": "…", "read_once": true, "has_password": true,
 "total_size": 123, "state": "ready|claimed|consumed|locked|expired|uploading",
 "opens": [{"at": "…", "ip": "203.0.113.7", "completed": true}]}
```

## 3. Public surface

| Method and path | Request | Success |
|---|---|---|
| `GET /s/{id}` | — | `200` viewer HTML. No storage read, no state change. |
| `POST /v1/shares/{id}/info` | `{"link_proof"}` | `200 {"header", "expires_at", "read_once", "has_password"}` |
| `POST /v1/shares/{id}/claim` | `{"link_proof", "open_proof"}` | `200 {"claim_token", "claim_expires_at"}` |
| `GET /v1/shares/{id}/objects/{i}` | `Authorization: Claim <claim_token>`; optional `Range` | `200` or `206`, `application/octet-stream` |
| `POST /v1/shares/{id}/complete` | `Authorization: Claim <claim_token>` | `204` |

The service checks `link_proof` before `open_proof`. A wrong `link_proof` returns `not_available` and is not counted as an attempt.

`Range` takes one `bytes=` range: `a-b`, `a-` or `-n`. A range that starts at or past the object's end returns `416` with `Content-Range: bytes */<size>` and `{"error": "invalid_request"}`. Several ranges or a malformed value are ignored, and the whole object comes back with `200`.

Test fixtures for every body, header, time, route and part rule in §2 to §4 are in `crates/share-workflow/tests/vectors/share-v1-wire.json`. The service, the client and the viewer each load that file in their own tests.

## 4. Errors

Body: `{"error": "<code>"}`. `wrong_proof` adds `"attempts_remaining": <integer>`.

| Code | HTTP | When |
|---|---|---|
| `invalid_request` | 400 | Bad JSON, unknown or duplicate fields, a value out of range, an invalid header |
| `unauthorized` | 401 | Missing, expired or unknown token or enrolment code |
| `device_revoked` | 401 | The device or its sender was revoked or disabled |
| `forbidden` | 403 | Not the caller's share |
| `wrong_proof` | 403 | Correct `link_proof`, wrong `open_proof` |
| `not_found` | 404 | Unknown route |
| `not_available` | 404 | Share missing, expired, consumed or locked, or wrong `link_proof` |
| `conflict` | 409 | Share ID taken or tombstoned, idempotency mismatch, part already written, PUT after commit |
| `too_large` | 413 | A size, count or quota limit, except the two limits on unfinished uploads |
| `rate_limited` | 429 | Too many requests, or the device reached a limit on unfinished uploads (their number on create, their bytes on a part) |
| `service_unavailable` | 503 | Storage or another dependency failed. Nothing changed. |

## 5. Share states

```text
uploading ──commit──► ready ──claim (read-once)──► claimed ──complete / window ends──► consumed
                        ├──10 wrong passwords──► locked
                        └──expires_at──────────► expired
```

Reusable shares stay `ready` when claimed. `consumed`, `locked` and `expired` keep no ciphertext. A tombstone keeps each `share_id` from being created again.

## 6. Versioning

A change to any rule in §1 needs a new envelope version and a new link version digit. A new optional response field is a compatible change. A new request field or error code needs `share-v2`.
