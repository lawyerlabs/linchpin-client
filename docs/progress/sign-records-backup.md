# Filed Sign records in the guided backup

2026-12-26. `linchpin-backup` of `deploy/compose` now includes `app-state/records/` and
`app-state/draft.key`. The key encrypts the records. Sign drafts stay out. Archive version 4.
Versions 1 to 3 still restore. A backup fails if records exist and the key is missing.

Checked with synthetic data: `go test ./...` in `deploy/firm/backup`. A one-time run filed a
record with the app's `RecordStore`, made a backup, restored it into empty folders and read it
again with `RecordStore`. Not checked: the backup and restore containers in a running stack.
