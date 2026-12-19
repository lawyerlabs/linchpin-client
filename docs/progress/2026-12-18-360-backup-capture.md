# #360: consistent backup capture (T06a)

Added a consistent capture path in `deploy/firm/backup/capture.go` for the
fixture module `linchpin.local/firm-backup-fixture`. `Capture(src, dst,
recipient, identity, manifest)` seals a caller-named `snapshot.Manifest` from an
injectable source root, verifies an offline scratch restore, then publishes the
encrypted archive atomically under an injectable destination root. It returns
`Evidence{Archive, SHA256}` only on success. On failure it returns zero
`Evidence` and removes the published name where it can; an interrupted process
may leave a complete archive but never `Evidence` for it. Publication never
replaces an existing archive. The source root must contain exactly the manifest's
entries, and the caller keeps source and destination separate.

Consistency is an explicit quiescence contract, not a live raw copy: the caller
must stop and join the source's writers before the call. `snapshot.SealManifest`
is a best-effort backstop — after reading each entry it re-stats it (inode,
size, mtime) and refuses a source that visibly changed. A same-size rewrite
within one mtime tick can escape it, but the published bytes are always bound to
the manifest digests, so a torn or mixed payload is never published. Seal and
restore share one entry-name validator (flat, unique, no separator or NUL). No SQLite driver or online-backup
API was added; capturing WAL-mode database files consistently remains the
caller's responsibility, as `docs/plans/auth-browser-pilot.md` and
`docs/auth-rp-recovery.md` require.

`snapshot/snapshot.go` was generalized additively: a new exported `Manifest`,
`SealManifest`, `RestoreManifest` and `VerifyManifest` sit on the existing v1
format and `seal`/`restore` internals. The existing `Seal`/`Restore` signatures
and the `rehearsal` consumer are unchanged. `backup.go` gained the shared
`publish`/`syncDir` publication path used by both `Create` and `Capture`.

Out of scope, recorded as remaining gates: key custody (T06b); scheduling,
destination policy and monitoring (T06b/T06c); the restore-to-hardware path
(T06c); nested trees such as Share `blobs/` (manifest names are flat); and
Windows durability, where the link-count and directory-sync checks fail closed.

Commands run from `deploy/firm/backup/` on Go 1.26.8 linux/amd64:

- `gofmt -l .` — empty.
- `go vet ./...` — clean.
- `go test -count=1 ./...` — all four packages pass.
- `go test -race -count=1 ./...` — all four packages pass, including the
  concurrent-writes capture test.
- `git diff --check` — clean.

Tests added (`capture_test.go`): capture publishes a verified archive and leaves
no scratch/partial files; an interrupted capture (hook error before publish)
leaves no archive and zero evidence; a source that no longer matches the
manifest is refused; an existing archive is not replaced; a corrupted archive
fails `snapshot.VerifyManifest` without writing files; and a capture racing a
writer either refuses or publishes an archive that verifies against the manifest.
`snapshot/manifest_test.go` adds a deterministic write-during-capture refusal
test via an internal hook.

Non-evidence: this is a synthetic fixture capture path, not a production backup.
No archive was produced from live firm state; no production key was generated,
stored or rotated; no schedule, destination, restore-to-hardware drill, Windows
durability or independent security review was performed. ADR 0015 §6 and the
repository README record the remaining gates.
