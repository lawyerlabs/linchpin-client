# Free user-run backup and second-host restore

The existing guided setup backup is user-run and has no payment step. It
creates one encrypted `.age` archive, verifies the archive before publication,
and provides an offline `backup check` command. The user guide documents the
recovery key, file exclusions and empty-install restore. This work adds the
[reproducible second-host drill](../../docs/operations/free-backup-second-host-drill.md).

The Stage 5 evidence in lawyerlabs/linchpin-ops#236 reports an encrypted backup
and restore into a new data directory on the same computer. It is useful
same-host evidence, not cross-host proof.

The cross-host test has no qualification result. It needs access to a second Linux host or disposable Linux VM with its own
kernel, filesystem and Docker Engine, plus a synthetic source install, an
empty target install, a private recovery-key channel and an authenticated
artifact-transfer path. Host A must remain stopped after transfer because the
archive contains its Tailscale identities.

Local synthetic proof on Linux amd64 with Go 1.26.8:

- `go test -count=1 ./...` from `deploy/firm/backup` passed all five packages,
  including the guided `stackbackup` CLI tests.
- `go vet ./...` from `deploy/firm/backup` passed.

These tests exercise the backup implementation with temporary synthetic state;
they do not start the guided Docker stack or qualify a second host. The required
second-host run is still open for lack of an authorized destination.
