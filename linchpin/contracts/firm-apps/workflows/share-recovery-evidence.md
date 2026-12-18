# Share recovery evidence proposal

Part of #220. Operations records the result of each backup or restore
rehearsal using the [Share runbook](../../../../docs/operations/share.md).
The private Share management surface from #219 can expose a redacted view
to an authorized firm administrator once the owners agree its contract.

## Record two observations

| Observation | What Operations records |
| --- | --- |
| Successful backup | Completion time in UTC, opaque backup reference, and confirmation that the archive captures a consistent Share state. |
| Verified restore | Completion time in UTC, the backup reference used, and results for database integrity, the recovery canary, consumed-link refusal and revoked-device refusal. |

Bind each observation to the Share installation ID, canonical recipient
origin, deployed bundle identity and an opaque reference to the underlying
evidence. Identify the checking operator in the restricted evidence record.
Expose the observation time and evidence reference in Admin. Keep archive
paths, credentials, share links and document data out of the response.

A newer successful backup can coexist with an older verified restore.
Display both dates independently. A completed restore checks one backup
and bundle, and does not verify subsequent backups. Only show an observation
as current when its installation, origin and bundle match and it meets the
Operations-approved freshness window. Missing, stale or mismatched evidence
shows as unverified. A later failed attempt does not become a successful
backup or restore, and the last successful observation stays explicitly
historical when the current check fails.

## Synthetic qualification

The existing Stage 7 report records an isolated quiescent backup and
restore, integrity and canary checks, and refusal of both consumed links
and revoked devices. It also records the tested server bundle hash. See the
[Stage 7 evidence](../../../../docs/progress/2026-12-14-share-stage7-operations.md).
Its aggregate result flags do not supply separately timed backup and restore
observations bound to a firm installation. Use Stage 7 as the qualification
procedure for a future producer, and keep its results scoped to that fixture.

Before enabling the Admin read, Operations and Share must agree the evidence
producer, retention and freshness window, and the interpretation of the
bundle identifier. Exercise independent observation dates, missing evidence,
origin or bundle changes, and a later failed restore with synthetic records.
