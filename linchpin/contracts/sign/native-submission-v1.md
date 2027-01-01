# Native confirmed submission, development contract v1

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../../../docs/adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.
> The browser application still uses this submission path. For the current
> specification, see [Sign PWA](../../../docs/specs/sign-pwa.md).

Implements the native #119/#108 boundary and #79 accounting against the existing
loopback signing adapter and a stub provider. This does not qualify staff sign-in,
a real provider, a repository transfer or production Send. ADR 0012 decision 8
continues to apply. Provider tokens/team selection stay server-side. The owner
confirmed in this task that an acceptance spanning UTC months counts in the month
when the service confirms provider acceptance, not when dispatch started.

## HTTP and snapshot binding

Authenticate before reading any body. New native endpoints are:

- `POST /v1/submissions/{request_id}`: explicit confirmed Send only.
- `GET /v1/submissions/{request_id}`: read-only recovery; never dispatch.

`request_id` is 32 lowercase hexadecimal random characters, generated and saved
locally before the first POST. The service binds each ID to the authenticated
caller and exact request bytes. Different callers cannot open each other's IDs.
The interim caller identity is derived from the configured development bearer
credential, not a caller-supplied identity/header. It is not staff authentication.

POST has exactly one JSON content type, no content encoding or query string, and
one `X-Sign-Snapshot-SHA256` header: lowercase SHA-256 of the exact JSON body bytes.
The body is bounded to a base64-encoded 10 MiB PDF plus bounded metadata:

```text
{
  "pdf": <base64 of immutable reviewed PDF bytes>,
  "package": <existing packageInput JSON>,
  "destination_id": <service-approved filing destination ID>,
  "destination_note": <reviewed local destination note>
}
```

The PDF hash must match `package.sha256`. Package validation/reconciliation and
complete recipient/signature checks reuse the existing adapter operations. New
native requests must already be canonical (including trimmed title and rounded
coordinates); reject input that existing validation would silently normalize.
The client displays the exact request title and approved destination at confirm.
Changing the PDF, recipients/contacts, placements, message or destination note
invalidates confirmation. The service checks its configured destination ID before
any provider request. `SIGNING_FILING_DESTINATION_ID` configures the development
candidate; absent configuration leaves native submission unavailable. An ID alone
is not proof of repository access or filing, which remains subsequent work.

## Durable operations and replies

The service writes a private, versioned submission journal before provider creation,
and records the provider reference before distribution. Every persisted unfinished
intent recovers as outcome unknown; neither a GET nor a duplicate POST continues it.
Same caller/ID with the same snapshot returns the recorded result without provider
creation, mutation or distribution. A changed snapshot for an existing ID is rejected.
Keep the existing `uncertain-sends.json` markers; preserve them on upgrade and keep
unknown new references blocked in that legacy path too. Invalid, unknown-version or
unreadable durable state fails closed, including the legacy create route.

A confirmed provider acceptance is durably recorded before returning success.
That recorded result survives a lost app response and service reconstruction.
Failure to persist it leaves the pre-existing unknown block; never report counted
acceptance or permission to retry. No UI reset, Clear or Retry for unknown intent.
The stopped-service legacy marker procedure does not clear native journal records.
Native reconciliation/accounting requires the owning issue's operator disposition;
there is no journal reset or user-facing clear/retry endpoint. Until then, native
unknown records remain blocked. Never remove accepted history to permit a resend.

Recorded replies include `request_id`, `snapshot_sha256`, PDF `sha256`,
`package_digest` when available, `draft_reference` when available, `status`,
`send_block` (always present, null or a string), and a bounded known `reason` for
rejections. States are `send_accepted`, `outcome_unknown`, or `rejected`.
The client accepts only known states with exact request/PDF/snapshot correlation.
Missing/unknown block state, malformed responses and failed recovery stay blocked.
Provider acceptance is not email delivery or signer completion. A known, correlated
pre-dispatch rejection can be corrected and freshly reviewed before a new explicit
Send; an unknown submission cannot be cleared by editing or reopening the draft.

Destination notes are limited to 500 Unicode characters in both client and service.

## Deployment-wide allowance

Count only durably recorded acceptances in the UTC month of confirmation. Derive
usage from journaled accepted records so recovery cannot count twice. In hosted
firm mode, all staff share ten confirmed sends per connected Free firm per UTC
calendar month. In single-firm mode, all callers and both native and legacy send
paths share ten confirmed sends per deployment per UTC calendar month. A Paid
plan has no monthly limit. Check authorization and allowance before distribution; the new
native path also checks before upload so known exhaustion creates no remote draft.
Unknown outcomes remain uncounted and blocked. Rejections/preparation consume none.
Concurrent requests share the existing handler admission gate; a busy caller gets
no provider operation. A 503 reply with `status: "rejected"`, `reason:
"service_busy"` and the matching request ID and snapshot means that this request
was not recorded and not sent. The same request can come again. A 503 reply with
only `{"error":"service_busy"}` says nothing about the request; its outcome stays
unknown until a GET. The prototype has one configured service writer/process;
multiple service writers over one directory are not qualified by handler tests.
Use the server's UTC clock. If allowance/state cannot be verified, do not dispatch.
Do not claim Windows/macOS, OS-crash or distributed exactly-once proof from mocks.

## Required local evidence

Use original synthetic PDFs and a real adapter HTTP handler/state directory with
a stub provider. Cover exact package/PDF/caller binding; destination mismatch;
no calls before confirmation; duplicate IDs with same and changed payloads;
accepted response loss and fresh-client GET with zero redispatch; genuine provider
uncertainty, invalid block responses and corrupt state; acceptance-persistence
failure; ten accepts and a rejected eleventh in single-firm mode and in hosted
firm mode, shared callers, UTC month rollover,
month-spanning acceptance and concurrent sends. No live invitations or credentials.
