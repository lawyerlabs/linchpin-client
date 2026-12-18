# #360: backup v1 archive and key-custody prerequisite (fixture only)

Added `deploy/firm/backup/snapshot/vector_test.go`, an independent v1 archive
test vector, in the fixture module `linchpin.local/firm-backup-fixture`. The
test builds the v1 payload, including literal role names and order, instead of
calling `Seal` or using its role constants, so the on-disk format is pinned
independently of the implementation. It generates a per-run X25519 identity and
commits no private key material. `Restore` must accept that vector and return
the exact roles. The same file requires rejection of an empty or non-age
archive, a passphrase (scrypt) archive presented with an X25519 identity, a
tampered age header, oversize ciphertext, and a missing recipient or identity,
and checks that a rejected archive writes no file. X25519-only key types are
enforced by the existing `Seal` and `Restore` signatures. No operator key-string
parser, production key custody, key UI or custody manager was added, and no
dependency changed.

Commands run from `deploy/firm/backup/` on Go 1.26.8 linux/amd64:

- `gofmt -l .` — empty.
- `go vet ./...` — clean.
- `go test -count=1 ./...` — all four packages pass.
- `go test -race -count=1 ./...` — all four packages pass.
- `go test -count=1 -run 'V1Vector|InvalidArchives|MissingRecipient' -v ./snapshot/` — new tests pass, including the scrypt, non-age, tampered-header and oversize-ciphertext cases.
- `git diff --check` — clean.

Independent code review approved the slice with documentation/test-precision
advisories. The vector now uses literal role names, direct oversize coverage was
added, the upstream-only parser test was removed, and the documentation was
narrowed to the typed API and actual tests. Re-review approved the result with
no new in-scope correctness, security, data-loss or truthfulness finding. This
was a review of the fixture diff, not live-stack or Windows security
qualification.

No build-tag integration test exists in this module (`grep -rn 'go:build'
deploy/firm` returns nothing), so no tagged integration run was performed. No
live Docker, no external credential and no qualifying prerequisite was used.

Non-evidence: this is a synthetic fixture test vector, not a production
archive, production key custody, a scheduled backup, live quiescence, Windows
durability or restore qualification. No archive was produced from live state;
no production key was generated or stored in the archive or backup tree; no
restore was performed on separate hardware. The repository documentation and
ADR 0015 §6 record the remaining gates: the library stays fixture-only and
production readiness waits for the manual second-hardware restore drill.
