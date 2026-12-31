# Signed update backup safety

`linchpin-stack update` now refuses a stack without its signed backup service.
It stops the previous release, runs the existing backup command, and proceeds
only after that command has read the encrypted archive back and verified its
contents. A failed backup causes the tool to start and health-check the previous
release before returning an error; if that cannot be confirmed, it reports
manual recovery. The backup container has a stable per-stack name so a later
`recover` removes an orphaned backup process before starting services.

The backup command estimates the archive size and checks free space in
`backups/` before writing. It writes to a private partial file, verifies the
archive, syncs the file, publishes it without replacing another backup, and
syncs the containing directory. A subsequent run removes a stale partial left
by an interrupted process. Existing archive contents include stack state and
configuration; the plugin vault key remains outside the archive.

## Synthetic qualification

- Firm Setup library: 286 passed, 1 ignored. Its update tests use the fake
  Docker command to check the backup call order, missing-service refusal,
  backup-failure refusal, and recovery behavior.
- `deploy/firm/backup`: `go test ./...` passed. The stackbackup tests exercise
  encrypted archive verification and restore, included configuration, free
  space estimation, and stale partial cleanup.

These process-level tests do not simulate an actual power loss. The update
recovery tests exercise interrupted states with synthetic files. The
independent second-host restore in
[`free-backup-second-host-drill.md`](../operations/free-backup-second-host-drill.md)
was not run here, and Auth schema 13 downgrade compatibility remains a
separate candidate qualification.
