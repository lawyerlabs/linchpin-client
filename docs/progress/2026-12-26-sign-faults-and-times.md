# Sign: fault messages and signing times (2026-12-26)

- The Sign page shows plain text for `recipients_mismatch`, `filing_failed` and
  `hosted_unavailable`. The two new faults are stored with the request.
- The filed record holds each signer's `signed_at` from the hosted service.
- `completed_at` is empty in new records. The hosted service reports no
  completion time. Records filed earlier keep their old values.
- Completed copies show `Last signature`, not the filing time.
- Verified with synthetic tests only. No live hosted service or browser run.
