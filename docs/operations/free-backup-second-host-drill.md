# Synthetic backup and restore on a second host

This runbook qualifies the guided setup's user-run backup without payment. Use
synthetic records only. A passing run needs two independent Linux hosts (or a
Linux host and a disposable VM), each with its own filesystem, kernel and Docker
Engine. A second folder, container, Compose project or Docker context to the
same daemon is not a second host. The cross-host run remains unqualified until
the restore succeeds on the second host.

## Prerequisites

- Host A has a disposable guided setup using one exact Linchpin revision and
  image digest. Host B has a fresh install prepared with the same revision and
  digest, the same `TS_HOSTNAME`, and empty `data/` directories.
- Both hosts run Linux with Docker Engine and Docker Compose 2.24.4 or newer.
  Windows/WSL and Mac are not qualified by this drill.
- The recovery key is available to the operator through a private, separate
  channel. It is not in `.env`, the archive, shell history, a command argument,
  logs, Git, or the transferred archive directory.
- Host A contains synthetic records whose identifiers and expected contents
  the operator recorded before backup. Do not use a real firm, person, passkey,
  document, plugin credential or Sign request.
- Use a disposable test tailnet for Host A's Tailscale identities. Host B
  must have no data to preserve and must never join a production tailnet.

## Make and transfer the backup

On Host A, in the guided Compose stack folder, stop the stack and create the
archive:

```sh
docker compose stop
docker compose run --rm backup
```

The first run displays the recovery key once and asks for it again. Preserve it
separately. The backup command reads the completed archive back before
publishing its name. Replace the example filename with the exact one reported
by the backup command. Check that file and record its filename, size and
SHA-256 outside the repository:

```sh
BACKUP_FILE='backups/REPLACE-WITH-REPORTED-FILENAME.age'
docker compose run --rm backup check "$BACKUP_FILE"
wc -c < "$BACKUP_FILE"
sha256sum "$BACKUP_FILE"
```

Transfer that one `.age` file to Host B's stack `backups/` directory
with an authenticated, access-controlled file transfer. For SSH, the command
shape is:

```sh
scp -p "$BACKUP_FILE" "$TARGET_USER@$TARGET_HOST:$TARGET_BACKUP_DIR/"
```

Enter the actual values locally. Transfer the recovery key separately through
the private channel. In Host B’s stack folder, set
`BACKUP_FILE` to the same relative filename. Run `sha256sum "$BACKUP_FILE"`
and compare the result with Host A before restore.

## Verify and restore on Host B

Keep Host A stopped and do not start it again. On Host B, unpack the same
guided download and use the same image digest. In `.env`, set `TS_HOSTNAME`
to Host A's value and set `RUN_UID` and `RUN_GID` to the results of `id -u`
and `id -g` on Host B. Start with an empty data directory and skip setup and
enrolment. For signed releases, follow
[Prepare the guided setup](../../deploy/compose/RELEASE.md#prepare-the-guided-setup)
through image preparation and substitute this restore for the init step.
Check the copied archive, then restore it only if the check succeeds:

```sh
docker compose run --rm backup check "$BACKUP_FILE" &&
  docker compose run --rm restore "$BACKUP_FILE"
```

Type the recovery key only at the hidden prompt and confirm the restore when
asked. The restore refuses nonempty destination data. If it stops partway,
leave the stack stopped and run restore again; do not run setup or start the
stack on partial data. Once restore succeeds, start a pilot stack with
`docker compose up -d`. For a signed release, complete
[Install](../../deploy/compose/RELEASE.md#install).

After the stack is healthy, verify each recorded synthetic identifier and its
expected content in the app. Confirm the synthetic administrator can use the
restored passkey and the restored Share link still resolves. Record the host
identity, Linchpin revision and image digest, archive checksum, check result,
restore result, health result and canary comparisons. Do not include the
recovery key or canary contents in the evidence. Keep the original host stopped
throughout the check to prevent duplicate Tailscale identity use.

## Exclusions and limits

- Sign drafts, outstanding requests and their send history are included in new
  format 6 archives. Check draft access and the status of outstanding requests
  after restore. Format 5 and earlier omit them.
- Saved plugin keys are encrypted in the archive, but their vault key is not;
  re-save those keys after restore.
- The archive is manual and user-held. This flow adds no schedule, retention,
  off-host monitoring or recovery if the separate key is lost.
- A restore requires the same Linchpin version and `TS_HOSTNAME`. Access
  removed after backup is present again in the restored state.
- Same-host restore evidence does not pass this drill. Windows/WSL, Mac,
  production data and production readiness remain separate qualifications.
