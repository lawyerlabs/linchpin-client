# Self-service Sign registration, version 1

This contract covers three callers. All values below are synthetic.

| Caller | Server |
|---|---|
| The Linchpin app of a firm | Licensing service (Ops) |
| The Linchpin app of a firm | Sign service |
| Sign service | Licensing service (Ops) |

## Common rules

- HTTPS only. JSON bodies. A request body to Ops is at most 2048 bytes.
- `deployment` is the lowercase UUID of the installation. `credential` is its 32 random
  bytes as base64url without padding. Both already exist for licensing
  (`POST /v1/firm/enrol`). Ops keeps only the SHA-256 of the credential.
- Times are Unix seconds, UTC.
- A server ignores request fields that it does not know. A client ignores response
  fields that it does not know. A client treats an unknown `state` as "not available".
- A new error from these routes is `{"error":"<code>"}`. A server never puts the
  credential, the token or another firm's data in a reply or a log.
- Ops replies have `Cache-Control: no-store`. The app sends `User-Agent: linchpin-app`.

### When the app calls

The app calls neither service until an administrator selects Register. An installation
that was connected by hand before this version (its saved settings already name the
Sign service) may ask `GET /v1/allowance` without a registration.

## Registration states

| `state` | Meaning |
|---|---|
| `none` | This installation is enrolled but has no registration. |
| `pending` | A confirmation link was sent and was not used. |
| `expired` | The link expired unused. Register again for a new link. |
| `under_review` | The email is confirmed. An operator must review it. |
| `active` | Confirmed, and this installation holds the account. |
| `move_required` | The email is confirmed, but another installation holds the account. |
| `moved` | The account moved to another installation. This one no longer sends. |
| `suspended` | No new sends. Reading and collecting signed copies still work. |
| `deactivated` | The administrator turned Sign off. No new sends. |
| `revoked` | Blocked. Every Sign request is refused. |

## App to Ops

### `POST /v1/sign/register`

One call. It enrols the installation if it is not yet enrolled, with the same rules as
`/v1/firm/enrol`. It starts a registration, sends a new link for a pending or expired
one, or asks to change the email of an active one.

```json
{
  "deployment": "123e4567-e89b-12d3-a456-426614174000",
  "credential": "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8",
  "email": "admin@example.test",
  "terms_version": "2026-12-31-draft"
}
```

`email` is at most 254 bytes, has one `@`, and has no space or control character. Ops
compares it in lower case. `terms_version` matches `^[A-Za-z0-9._-]{1,32}$`; Ops stores it.

`200`: the registration, as `POST /v1/sign/registration` returns it.

```json
{
  "state": "pending",
  "email": "admin@example.test",
  "code": "482913",
  "expires_at": 1798848000
}
```

- `code` is six digits. The app and the email show the same code so that a person can
  compare them. It is not a secret and nobody types it. It stays the same when the link
  is sent again to the same address.
- The reply does not say whether the address already has an account.
- A repeat with the same address returns the same pending registration and sends a new
  link. The earlier link stops working.
- A different address while `pending` or `expired` replaces the address.
- A different address while `active` keeps the account active. The reply adds
  `pending_email`, `code` and `expires_at`. The address changes when the new one is
  confirmed; Ops then tells the old address. An address that has another account is
  refused on the confirmation page.

| Status | `error` | When | App shows |
|---|---|---|---|
| 400 | `invalid_request` | Body or identity is malformed | Unavailable |
| 400 | `invalid_email` | The address is not valid | Check the address |
| 409 | `deployment_conflict` | Another credential holds this deployment, or it is revoked | Contact Linchpin |
| 429 | `rate_limited` | A limit; `Retry-After` in seconds | Try again later |
| 503 | `registration_closed` | Registration is switched off. Ops stores nothing | Not available yet |
| 503 | `unavailable` | Ops cannot store or send | Try again later |
| 404 | (any body) | Ops has no such feature | Not available yet |

Limits: per client address; per email address 3, then 1 in 10 minutes; a global limit.

### `POST /v1/sign/registration`

The state of this installation. The app asks while Admin > Signing or Get started is
open, not more than once in 5 seconds.

```json
{
  "deployment": "123e4567-e89b-12d3-a456-426614174000",
  "credential": "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8"
}
```

`200`, for example:

```json
{ "state": "active", "email": "admin@example.test" }
```

```json
{ "state": "under_review", "email": "admin@example.test", "contact": "support@example.test" }
```

```json
{ "state": "none" }
```

`contact` is optional and is present for `under_review`, `suspended` and `revoked`.
`403` `forbidden`: unknown deployment or wrong credential. `429` and `503` as above.
This route, `move` and `deactivate` keep working when registration is switched off.

### `POST /v1/sign/move`

Same body as `registration`. Allowed only in `move_required`, after the email was
confirmed from this installation. The account and its count of sends move here; the
earlier installation becomes `moved`. `200` with `{"state":"active",...}`. A repeat is
accepted. `409` `not_verified` in another state. `429` `move_limit` after 3 moves in
30 days.

### `POST /v1/sign/deactivate`

Same body. Turns free Sign off: no new sends; requests already sent can finish and be
collected. `200` with `{"state":"deactivated",...}`. A repeat is accepted. `409`
`not_active` when there is no registration. To turn Sign on again, register with the
same address and confirm it.

### `POST /v1/sign/rotate`

Replaces the credential. The body adds `"new_credential"` (32 random bytes, base64url)
to the `registration` body. `204`. A repeat with the new credential as `credential` and
`new_credential` is accepted. `403` `forbidden` for a wrong current credential. The app
does not call this in 0.1.1.

### Confirmation link

Ops sends one plain-text email with the code and a link
`https://<ops>/sign/confirm?token=<random>`. The token is random, single use, stored as
a hash and valid for 24 hours. `GET` shows a page with a Confirm button and changes
nothing. `POST` confirms. A used or expired link says so and changes nothing.

## Sign service to Ops

### `POST /v1/firm/check` (extended)

The request can add the accepted sends of the current month, for the operator. Ops
records the time of the call as the last contact.

```json
{
  "deployment": "123e4567-e89b-12d3-a456-426614174000",
  "credential": "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8",
  "usage": { "month": "2026-12", "accepted": 3 }
}
```

`200`:

```json
{ "plan": "free", "account": "0f1e2d3c4b5a69788796a5b4c3d2e1f0", "state": "active" }
```

- `plan` and `expires_at` do not change.
- `account` is 32 lowercase hex characters. It is absent for a firm that an operator
  added by hand and that never registered. Such a firm keeps its deployment ID as its
  account, with the same folders and counts.
- `state` is `active`, `suspended` or `deactivated`. When it is absent, treat it as
  `active`.
- `403` as before for an unknown deployment, a wrong credential, a revoked enrolment, a
  revoked account and a `moved` installation.

## App to Sign service

Headers, as for submissions: `Authorization: Bearer <credential>`,
`X-Linchpin-Deployment` and `X-Linchpin-User` (32 hex).

### `GET /v1/allowance`

The first call for an active account without a team assigns a free team.

```json
{
  "state": "active",
  "plan": "free",
  "used": 3,
  "limit": 10,
  "remaining": 7,
  "resets_at": 1801526400,
  "observed_at": 1798761600
}
```

`limit` and `remaining` are `null` when the plan has no limit. `state` is `active`,
`suspended` or `deactivated`. `resets_at` is 00:00 UTC on the first day of the next
month; the app shows it in local time.

| Status | `error` | When |
|---|---|---|
| 401 | `not_authenticated` | A header is missing or malformed |
| 403 | `access_denied` | Not registered, or revoked, or moved |
| 503 | `no_free_slot` | No team is free |
| 503 | `admission_unavailable`, `state_unavailable` | Ops or local state cannot answer |

The app says Active only after a `200`. After `active` from Ops, any other answer
(a `404` from an earlier Sign service included) means "Registered. The signing service
isn't ready yet." `GET /v1/destination` answers for the same account with a
`destination_id` and `firm_mail_ready`.

### One send

One accepted signature request is one send. The limit is 10 in a UTC month.

At the limit, `POST /v1/submissions/{id}` answers `429` with the recorded rejection as
before, and adds `resets_at`:

```json
{
  "request_id": "00112233445566778899aabbccddeeff",
  "snapshot_sha256": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
  "sha256": "",
  "package_digest": "",
  "draft_reference": "",
  "status": "rejected",
  "send_block": null,
  "reason": "allowance_exhausted",
  "error": "allowance_exhausted",
  "resets_at": 1801526400
}
```

For a `suspended` or `deactivated` account, a new `POST` answers `403`
`{"error":"sending_suspended"}`. Nothing is recorded or sent. `GET` routes still work.

### `POST /v1/submissions/{id}/filed`

The app calls this after the signed record is saved on the firm's server. Empty body.
The `X-Linchpin-User` is the owner of the request.

`200`:

```json
{ "filed": true }
```

The service then deletes its copy of the documents and retries a failed delete. A repeat
answers `200`. `404` `not_found`; `409` `not_accepted` or `not_completed`. A `404` from
an earlier Sign service is not an error for the record: the app tries again later.
After deletion, the artifact routes answer `410` `deleted`.

The service deletes declined, expired and cancelled requests itself, 30 days after they
close. The app does not call for them.
