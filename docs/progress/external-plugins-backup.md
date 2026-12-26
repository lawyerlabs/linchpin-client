# External Plugins backup / restore (criterion 16)

Backup/restore of External Plugins state through the Go backup library in
`deploy/firm/backup`, proven end to end by an ignored Rust integration test.
Synthetic/fake keys only; no live CanLII call, deployment, or image work.

## What is backed up

The caller stages exactly four entries: `plugins.sqlite` (WAL checkpointed
after the service closes), `module-receipt`, and the files under
`plugin-keys/<sha256(package)>-<sha256(secret)>` (folders 0700, files 0600).
`plugin-keys/service.lock` is an empty lock, not state, and is excluded. The
CanLII projection folder is a copy recreated at startup, so it is not
archived. The files under `plugin-keys/` are encrypted. The vault key
(`plugin-vault.key`, or `vault_key_file`) is not in the archive: the operator
keeps a separate copy and puts it back before the first start. Without it, the
administrator saves the plugin keys again.

## Library changes (`deploy/firm/backup`)

- Nested manifest names are accepted in capture, verify, and restore.
  Validation is per path part: no absolute paths, `..`, `.`, empty parts,
  backslashes, NUL, duplicates, a name that is a folder of another, or
  reserved names in any part. The source must contain exactly the named
  entries at every level; links, hard links, and special files are refused
  at every level. `os.Root` confinement is unchanged.
- Flat manifests keep the v1 header; any nested name uses a v2 header, and
  restore requires the header to match the manifest's nestedness, so
  existing v1 archives still restore. A release without v2 support cannot
  restore a v2 archive. The flat payload format is unchanged.
- Restore creates parent folders 0700 and files 0600, syncs files and
  folders, and
  rolls back nested installs on failure (failure injected at each rename).
- Encryption is unchanged. No new dependency.

## End-to-end proof

`backup_restore_preserves_approvals_keys_and_receipt` in
`ee/services/plugins/tests/it/main.rs` (ignored; needs Go) drives the real
in-process service: upload, approve, enable, grant access, and two fake
keys. It checkpoints the WAL, stages the state with a synthetic signed LM1
receipt, captures and restores through a test-only Go helper
(`deploy/firm/backup/backup_helper_test.go`, not a shipped command; the
identity is loaded from a 0600 file, never argv, environment, logs, or the
archive), then reopens the service in a new folder with a new projection
mount. It proves that every row of every table is the same (approvals, installs,
access and audit); both keys
configured; a staff call reaches the backend; the projection has the same
key; the receipt verifies with the real `verify_module`, while a changed
receipt or a different deployment ID does not; and the archive contains no
fake key in plaintext. Wrong identity, damaged archive, and missing key
file each fail and leave the target unchanged.

## Not done / still open

- No shipped backup command, scheduler, production key custody, or
  restore-to-hardware drill; this is library plus test proof only.
- The e2e test is `#[ignore]`d because it needs the Go toolchain.
- Everything else listed as open in `deploy/firm/backup/README.md` stays
  open (key custody, scheduling, destinations, Windows durability).
