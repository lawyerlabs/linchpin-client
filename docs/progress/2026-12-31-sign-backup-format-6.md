# Sign recovery in desktop backup format 6

The guided backup includes encrypted Sign drafts, outstanding requests and their saved send
history, filed records, and `draft.key`. It takes the Sign store lock and omits interrupted
temporary draft writes. It refuses a format 6 archive with Sign data and a missing or
malformed key before publishing a backup or extracting a restore. The key check covers
file type, size and permissions. An archive check does not decrypt the individual records.

The Go backup tests restore a clean instance, retain Capture, read formats 1 through 5,
and reject invalid Sign archives without changing the target. The format 5 recovery
case retains filed Sign records and warns about missing drafts and requests.

Recovery reflects what had reached disk at the time of the backup. It cannot recover
later mail ledger updates or hosted artifacts that were erased after that time.

Format 6 also preserves the setup marker that requires registration and the private
registration record. The record contains the administrator email and whether Sign
worked before. It contains no code or expiry. The restored installation keeps its
deployment ID and licence credential. Ops still decides whether an outstanding code
has expired, a registration has activated, or the account moved. Restore does not
resend a code, confirm a registration or move an account.

Older archives, including Capture-only format 6 archives, omitted both registration files.
They still restore, but cannot
reconstruct whether an installation without the marker required registration or was
connected by hand. The restore warns about this omission.

New format 6 archives declare Sign recovery in the manifest. The offline check and
restore warn about Capture-only format 6 archives. A restore containing Sign draft
files pauses Sign mail before any restored service starts. The pause preserves the
archived send history and never changes the firm's mail settings or credentials.

While paused, Sign can check requests, collect and file completed documents, and
confirm filing. Invitations, completion copies and terminal notices stay pending.
Auth and other firm mail continue to use their existing settings.

1. Use the filename, timestamp and SHA-256 printed by the restore. The resume
   command repeats those values even after newer backups have been made. If the
   restored backup was made while mail was paused, the command also shows the
   earlier unresolved backup. Reconcile from that earlier time. You can confirm
   an archive hash with `docker compose run --rm backup check FILE`. Backups made
   during the pause require a helper that supports the format 6 mail-lineage
   identifier. Earlier helpers refuse those archives.
2. Check the firm mail server for Sign deliveries after the restored backup time.
   If any were sent, use a newer backup that has their send results. If those
   results are unavailable, keep Sign mail paused to avoid sending them again.
3. After reconciling deliveries, run `docker compose stop` and
   `docker compose run --rm backup resume-sign-mail`. Type `reconciled`, then run
   `docker compose up -d`. This removes the pause, so deferred mail can continue.
   Missing or damaged snapshot details leave the pause in force.

The desktop Compose entrypoints check an incomplete-restore marker in a dedicated
nonsecret directory. Before admitting an upgraded stack, a trusted startup
networkless helper checks for incomplete legacy recovery and rotates a readiness
token. Each service needs to observe a newly issued token before starting. The
services share a guard lock. Offline backup, restore, move and Sign mail resume
take it exclusively and fail immediately if a service is running. The key check
remains available, and issuing a new recovery key works while the services run if
another backup or recovery is idle. Restore still uses an independent network
holder that can start during recovery. Outstanding Sign lifecycle work remains accessible after
the editable draft age limit.
