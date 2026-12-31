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

1. Read the restored filename, time and SHA-256 printed by `restore` or
   `backup resume-sign-mail`. If the command shows an earlier unresolved backup,
   its time is the reconciliation cutoff. Otherwise use the restored backup time.
   `docker compose run --rm backup check FILE` confirms an archive hash. A backup
   made during a pause requires a helper that supports the format 6 mail-lineage
   identifier. Earlier helpers refuse those archives.
2. Compare the firm mail server's Sign deliveries since that cutoff with the
   restored send history. If deliveries are missing from the history, recover
   a backup that has their results. Leave Sign mail paused if the results are
   unavailable.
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
remains available. A new recovery key can be issued while services run
provided no backup or recovery is running. Restore still uses an independent network
holder that can start during recovery. Stop current services before using any
legacy backup, restore or move helper against the same installation. Legacy
writers do not hold the current guard lock. Outstanding Sign lifecycle work remains accessible after
the editable draft age limit.
