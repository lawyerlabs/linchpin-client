# Filed Sign records in the guided backup

2026-12-26. `linchpin-backup` of `deploy/compose` now includes `app-state/records/` and
`app-state/draft.key`. The key encrypts the records. Sign drafts stay out. Archive version 4.
Versions 1 to 3 still restore. A backup fails if records exist and the key is missing.

Checked with synthetic data: `go test ./...` in `deploy/firm/backup`. A one-time run filed a
record with the app's `RecordStore`, made a backup, restored it into empty folders and read it
again with `RecordStore`.

## Container stack run

2026-12-26, on this branch rebased on `dev`. A separate Compose project with synthetic Tailscale
devices ran Auth, the app, setup, `backup` and `restore`. The app made `draft.key`. A synthetic
record was filed with `RecordStore`, as the app's user. An administrator with a virtual passkey
read the list, the details and the three files from the app. Then: stop, `backup`, delete the
containers, volumes and `data/`, `restore`, start, sign in and read again.

- Served content, SHA-256, owner (`1000:1000`) and modes of `records/` and `draft.key` were the same.
- The only inventory difference was the empty `drafts/` folder. The app makes it again at start.

Limits of this run: the image had host-built programs on the Ubuntu base of the release image, with
empty Sign and Share browser modules. The licensing enrolment was skipped and no hosted service
ran. Share, Draft, plugins and CanLII did not start. Restore used the same computer and `RUN_UID`.
The release and pilot-zip rehearsals did not run.
