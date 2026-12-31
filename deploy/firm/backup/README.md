# Firm backup role and fixture library

> **`stackbackup/` is not a fixture.** It is the `backup` and `restore` command of the staff pilot
> in `deploy/compose`: a stopped-stack, streamed `age` archive with a key that only the firm holds.
> It does not use the library below, which holds at most 16 MiB in memory. It has no schedule and
> no off-site copy. See [DESKTOP.md](../../compose/DESKTOP.md#back-up-and-restore). The rest of
> this document is about the library only. `linchpin-stack update` runs the
> existing `backup` service while the previous stack is stopped. The service
> publishes only after reading the encrypted archive back and verifying its
> contents; update refuses to start the candidate if that step fails. The
> backup command checks the free space in `backups/` before writing and keeps
> prior archives. The archive contains the stack's configuration and restore
> data, except the plugin vault key, which must stay outside it.

### Capture recordings (archive format 6)

The stack backup includes all of `data/app-state/capture` except `lock` and temporary files
(`.tmp-*`): each person's sealed database and audio parts, and `capture.key`, the only key that
opens them. The speech model in `data/app-config/models/` is included too, so a restore needs no
download. Modes are kept, and the files go to the user that runs Linchpin on the new computer.

`backup` makes no file when `capture.data_dir` in `app.json` is not
`/instance/app-state/capture`, when `capture.key` is missing while `capture/staff/` has files, or
while Capture holds `capture/lock`. `backup check` says whether the file has Capture data and its
key, and how many audio parts.

This version reads formats 1 to 6. Formats before 6 hold no recordings or transcripts, and
`restore` says so before it asks for `yes`. An earlier version cannot read format 6. A restore
never replaces data, and checks the free space before it asks.

- Finish recordings before a backup. Parts that the browser has not sent yet are not on the
  server.
- A backup holds recordings that were deleted or expired later, and a restore brings them back.
  Audio with a finished transcript is deleted at the first start if it is past the person's
  retention setting. Audio without a finished transcript does not expire.
- Whoever has a backup and the recovery key can decrypt all recordings.
- Backups are not compressed or pruned. `linchpin-stack update` needs room for the backup and
  then for the rollback copy of the data, and it checks the second after it writes the first.
- `update` makes its backup with the release that is installed. An update from a release with
  format 5 or older therefore makes a backup without recordings: back up again after it.

**The library below is a synthetic experiment, not the stack backup implementation.**
The production backup and restore command is `stackbackup/`, built into the
backup image. Local tests do not establish a real power-loss recovery or pass
the independent second-host drill in
[`free-backup-second-host-drill.md`](../../../docs/operations/free-backup-second-host-drill.md).
ADR 0015 §6 records the operator-approved archive format (`filippo.io/age`
v1.4.0 with X25519 recipients and a versioned, authenticated archive).

## Implemented and tested vs fixture-only

- **Format and typed API:** a versioned, authenticated payload whose header,
  fixed role names and order, lengths and values a test pins independently of
  `Seal`. Flat manifests keep the v1 header; a manifest with any nested name
  uses a v2 header, and restore requires the header to match the manifest's
  nestedness, so existing v1 archives still restore. A release without v2
  support cannot restore a v2 archive. `Seal` and `Restore` accept only X25519 recipient and identity types;
  they provide no general `age` recipient API or operator key-string parser.
- **Tested rejection:** a scrypt archive presented with an X25519 identity,
  missing recipient or identity, wrong key, tampered, truncated, oversize,
  malformed and noncanonical archives are rejected before any scratch file
  exists. Publication never replaces an existing archive.
- **Fixture-only:** the only inputs are the three fixed synthetic literals.
  There is no source-directory reader, no scheduled run, no production
  backup-key custody, and no archive of live firm state. The link-count check
  fails closed where the platform exposes no link count (for example Windows),
  so `Seal` refuses rather than read state it cannot verify.
- **Key custody, scheduled verification and restore (T06b/T06c, library only):**
  `GenerateRecoveryKey` returns an in-memory X25519 identity and a printable
  recovery sheet with a short checksum line, and `ParseRecoverySheet` rejects a
  mistyped re-entry. `VerifyLatest` finds the newest published archive, verifies
  it offline and reports its date and staleness; a missing key, no archive and a
  corrupt, oversize or ambiguous newest archive are distinct errors that never
  report verified. `Restore` restores and verifies fully in scratch before
  replacing a target by rename, moves everything it displaces into a fresh
  retained directory, and on a returned error leaves the live entries as they
  were, except `ErrRestoreCommitted`, which means the restore applied but
  clearing its pending marker failed. These are library primitives: no scheduler, no persisted
  verification state and no production key custody.
- **Excluded by design:** no backup key is written into the archive or the
  backup tree. The archive is intended only for a protected offline local stage;
  the fixture does not enforce a destination.
- **Not qualified:** no production readiness until the manual restore drill on
  other hardware (ADR 0015 §6); no live quiescence, production key custody,
  scheduled backups, Windows durability or restore qualification is claimed.

## Consistent capture path (T06a)

`Capture` in `capture.go` closes only the *consistent capture* part of the gate.
It takes a caller-named `snapshot.Manifest` (entry names plus the SHA-256
each entry must have; names may be nested, e.g. `plugin-keys/<hash>-<hash>`),
seals those entries from an injectable source root,
verifies an offline scratch restore, and publishes the archive atomically under
an injectable destination root. The source root must contain exactly the
manifest's entries, and source and destination must not overlap (the caller
owns that separation). It never replaces an existing archive. On failure it
returns zero `Evidence` and removes the published name where it can; an
interrupted process may leave a complete archive but never `Evidence` for it, so
a caller cannot mistake a failed capture for a verified archive.

Consistency is a quiescence contract, not a live-file copy: the caller must stop
and join the source's writers before the call. `snapshot.SealManifest` is the
best-effort backstop — it re-stats every entry (inode, size, mtime) after
reading and refuses a source that visibly changed. A same-size rewrite within
one mtime tick can escape it; even then the published bytes are bound to the
manifest digests, so a torn or mixed payload is never published.
It does not use a SQLite driver or the SQLite online-backup API; the caller is
responsible for capturing WAL-mode database files consistently (online-backup
API or a stopped-service copy), per
[the Auth pilot plan](../../../docs/plans/auth-browser-pilot.md) and
[recovery notes](../../../docs/auth-rp-recovery.md).

Remaining gaps, deliberately out of scope here:

- **Key custody (T06b):** generation and a printable, checksummed recovery sheet
  now exist in memory, but there is no durable storage, rotation, setup-app
  handoff or operator key-string parser beyond the sheet; the caller still
  supplies recipient and identity to the capture path.
- **Scheduling and destinations (T06b/T06c):** no schedule, retention, remote or
  removable destination policy, monitoring or production sizing, and no
  persisted last-verified state, so `VerifyLatest` reports only the archive it
  just read.
- **Restore path (T06c):** `Restore` now replaces a target by rename and retains
  displaced entries, but there is no restore-to-hardware flow, no clone/identity
  handling and no live-service coordination; `Capture` still only verifies an
  offline scratch restore.
- **Nested trees (supported):** manifest names may be clean relative nested
  paths. Capture requires the source to contain exactly the named entries at
  every level and refuses absolute paths, `..`, `.`, empty parts, backslashes,
  NUL, duplicates, a name that is a folder of another, reserved names in any
  part, empty folders, and links, hard links or special files at every level. Restore creates
  parent folders 0700 and files 0600, syncs files and folders, and rolls back nested
  installs on failure. The caller still stages the state (for example, the
  External Plugins service's `service.lock` is excluded and its projection
  folder is recreated at startup, not archived).
- **Windows durability:** the link-count and directory-sync checks fail closed
  where the platform exposes no support.

## Firm settings entries

The production backup must name `firm-settings/firm-settings.bin` and `firm-settings/firm.key`. The
caller stages them from `firm_settings.state_dir`, or from `sign.state_dir` if that block is absent.
No production caller of this library exists yet. The guided setup's `stackbackup/` command
includes Sign's `drafts/`, `records/` and `draft.key` in the encrypted format 6 archive. Each draft
stores any outstanding request and its send ledger. The archive also protects the Sign
registration marker and private registration record alongside the deployment credentials.
Ops continues to decide registration and code status. Format 5 and earlier omitted the
drafts and registration files.

## Draft entries

ADR 0026 requires that a firm backup includes documents, versions, proceedings and the key. The
production backup must name every file in `state_dir` of the Draft service: `key`, `drafts/`,
`contents/`, `proceedings/`, `templates/`, `audit/` and `state/`. Stop the service first. A copy without `key`
cannot be opened, so the service refuses to start on it.

Draft upgrades the format of `key` in place when it first opens the state. The upgrade keeps
the same encryption key and makes older Draft binaries refuse to open the upgraded state.
Keep a complete pre-upgrade backup if an older binary must be restored. Its snapshot
contains only the work saved as of that backup.

To restore, put the whole folder back while the service is stopped, then start the service. A test
in `ee/services/draft` does this with synthetic documents.

The library in this folder holds at most 16 MiB in memory, and one document can be 10 MB. Thus
Draft needs the streamed method of `stackbackup/`. That program copies the whole `state_dir`.

## Executable fixture experiment

The separate Go module in this directory uses `filippo.io/age` v1.4.0 with
X25519 recipients and an in-memory identity, never command-line credentials.
Its original synthetic inputs are the three literals returned by `Fixture()`.
`Create` accepts only those exact values; it does not read a source directory or
accept arbitrary data. It reconstructs the fixed payload after validation, so
it neither reads live data nor relies on a caller's unsupported assertion that a
live filesystem is quiescent. This deliberately cannot back up a real or
caller-defined snapshot. Concurrent mutation of caller values is not supported.

The encrypted plaintext format is the exact byte sequence from `canonical()`:
`LINCHPIN-FIXTURE-SNAPSHOT-V1`, NUL, and the fixed `auth`, `share`, `stack`
role labels and fixture values. It has no variable paths, lengths, links or
metadata; exact equality rejects every other payload, including alternate
versions, duplicate roles, traversal and overflowing length claims. Ciphertext
is bounded at 4096 bytes and authenticated plaintext at 1024 bytes; the entire
plaintext is authenticated through EOF and checked before scratch files exist.

The caller must provide an `os.Root` for a private disposable directory it
exclusively controls. The implementation does not establish that directory's
provenance, protect against a hostile concurrent owner, or qualify filesystems.
It verifies a scratch restore, then syncs a temporary file and uses a hard link
to publish fixed `backup.age` atomically without overwrite. Filesystems without
hard-link support fail; directory sync, power-loss durability and Windows
semantics are not qualified. Success describes only this experiment, not an
operational backup or a readiness probe. Cleanup errors are returned; removal
of confidential data cannot be guaranteed after an OS or storage failure.

Run `go test -count=1 ./...` and `go vet ./...` in this directory with Go
1.25 or newer. The Go module is independent of the root workspace. Its test
keys are created in memory; test fixtures are authored here, not client data.
See `ATTRIBUTION.md`, `NOTICE` and `licenses/` for dependency notices.
Production quiescence, source validation, key custody, Windows durability and
independent security review remain separate gates.

## Recovery key, scheduled verification and restore (T06b/T06c, library only)

Three library primitives close parts of the T06b/T06c gaps for the manifest
capture path, with no scheduler, no persisted state and no Windows or live
state:

- **Recovery key (`recovery.go`):** `GenerateRecoveryKey` returns an in-memory
  X25519 identity and a printable sheet holding the age identity string and a
  short SHA-256 checksum line. `ParseRecoverySheet` accepts the identity back
  and rejects a wrong checksum or non-sheet text, so a mistyped re-entry is
  caught. A test asserts a `Capture` destination holds no identity bytes; the
  key is never written into an archive or the destination.
- **Scheduled verification (`verify.go`):** `VerifyLatest` picks the newest
  published `*.age` archive under a destination, authenticates it and checks it
  against the manifest with an offline scratch restore (`VerifyManifest`), and
  reports the archive's date and whether it is older than `maxAge`. A missing
  identity, no archive, a corrupt or oversize archive and two archives tied for
  newest are distinct errors (`ErrNoKey`, `ErrNoArchive`, `ErrCorrupt`,
  `ErrAmbiguous`) and never a verified `Status`. The archive is read through the
  snapshot size bound, so a huge file cannot exhaust memory.
  Because nothing is persisted, the reported date is the archive's mtime.
- **Restore (`restore.go`):** `Restore` authenticates and digest-checks the
  whole archive into a scratch directory under the target before it changes
  anything, then replaces the target's entries by rename. Each restore moves
  what it displaces into its own fresh `.previous-<random>` directory, so no
  earlier generation is ever overwritten. A wrong key or a corrupt or truncated
  archive changes nothing; a failure during the swap is rolled back, and tests
  inject a failure after every rename. The retained directory carries a pending
  marker until the restore finishes or rolls back: if the process stops mid-swap
  or the rollback fails, every later `Restore` refuses with
  `ErrRestorePending` until an operator resolves it from that directory; an
  incomplete rollback also keeps the scratch directory for that recovery. A
  failure after the swap commits returns `ErrRestoreCommitted`: the restored
  entries are live and the marker may remain. Process
  crash atomicity is therefore detection plus manual recovery, not a
  transaction. Manifest names using the reserved `.previous-`, `.scratch-` or
  marker names are refused. Top-level `.previous-*` names belong to this
  library and are never displaced, so callers must not use them. A failure
  after the swap, including scratch cleanup, returns `ErrRestoreCommitted`.
  Callers must own the target exclusively: stop
  writers and serialize restores, since `os.Root` confines paths but does not
  lock.

These are synthetic-fixture primitives: no schedule wiring, no persisted
last-verified state, no production key custody, and no second-hardware restore
drill (ADR 0015 §6), which still gates any production claim.

## Existing evidence, not a general backup implementation

- [ADR 0015 §6](../../../docs/adr/linchpin/0015-firm-container-stack.md)
  requires an encrypted local archive, a firm-held key and a checked scratch
  restore. It settles the format and library prerequisite; production key
  custody, scheduling and the second-hardware restore drill remain open.
- [Share stage 7](../../../docs/progress/2026-12-14-share-stage7-operations.md)
  records a synthetic stopped-service full-state restore, including offline WAL
  recovery and integrity/behavior checks. It does not prove Auth or stack-secret
  recovery, encrypted archive security, or production readiness.
- [Recovery core](../../../docs/progress/firm-setup-344-recovery-core.md)
  accepts a previously verified backup as an external input; it does not verify
  backups or provide an operational adapter. A nonempty reference alone is not
  evidence for this gate.

## Proposed fixed gate for a future production-oriented implementation

The only permitted target is a purpose-built, disposable synthetic fixture;
no live firm state, real credentials or documents. A caller assertion or a
marker file alone cannot establish that a source is synthetic or quiescent.
The trusted fixture harness must create the entire source itself, stop and join
all fixture writers before sealing it, and retain exclusive control until the
archive read completes. Unknown provenance, a running or unjoined writer,
changed contents, inaccessible state, or inability to establish that control
must refuse the attempt, not fall back to a live snapshot. Do not connect to a
network service or operate Docker, Tailscale or proprietary tools.

The harness owns one private fixture root containing distinct source, output
and scratch directories. No reads or writes outside that root are permitted,
except the executable/runtime needed to run the eventual test. Use root-relative
operations that cannot follow symlinks, hard links, mount points, special files,
path traversal or path aliases outside the designated directories; reject such
entries, including in the archive before extraction. Refuse overlapping
source, output and scratch directories. Never overwrite an existing archive;
failed attempts leave no archive advertised as verified and clean up scratch
without touching anything outside the fixture root.

The future approved format must provide authenticated encryption of both file
contents and archive metadata, using a reviewed, licence-approved library and
format, not a new cryptographic construction. The test secret must be obtained
through a private non-argv, non-environment channel under harness control; it
must never appear in command arguments, environment, output, logs, evidence or
the archive. Only synthetic non-secret test data may be archived. No plaintext
archive or decrypted copy may be written outside private scratch. Authentication
must succeed before any restored content is accepted; wrong secrets, corruption,
truncation and unsupported formats fail closed.

Bound each attempt to 60 seconds total, at most 128 regular files, 16 MiB total
uncompressed content, 16 MiB per file and 32 MiB archive input. Enforce limits
while reading and extracting, not only from untrusted advertised sizes. Reject
extra, missing, duplicate or unexpected paths and metadata; no links, devices or
absolute paths. These are proposed fixture limits, not production sizing.

A successful result requires all of the following in the same attempt:

1. The controlled source is quiescent and passes the fixture and path checks.
2. One authenticated encrypted archive is created within the output directory.
3. That exact archive is authenticated and restored into a fresh private scratch
   directory within the bounds, without any network or service startup.
4. The restored file set and bytes match the sealed source; fixture-specific
   offline validation passes; scratch is removed successfully.
5. A bounded check of the same completed attempt observes all these facts. An
   absent, stale, partial, mismatched, timed-out or unverifiable result is not
   ready. A prior successful run does not make a later failed run ready.

Do not use the gate to claim durable storage, a production recovery point,
application consistency, restore-to-new-hardware readiness, or cutover safety.
Do not invent an endpoint, command or evidence schema until its producer and
consumer are designed together.

## Acceptance cases for the future implementation

These are **specified future gate tests**, not claims about the executable
fixture experiment above. Each case uses a fresh harness-created synthetic fixture and checks
that only the designated fixture root was accessed. All failure cases must
produce no verified result and must not damage the source or any pre-existing
output.

| Case | Required observable result |
| --- | --- |
| Sealed quiescent fixture within every bound, correct secret | Exactly one encrypted archive; offline scratch restore equals the original paths and bytes; scratch removed; this attempt alone is ready. |
| Unknown source, external path, live writer, failed stop/join or source changes while read | Refuse; no verified archive and no readiness. |
| Symlink, hard link, special file, mount point, overlap or path escaping the fixture root | Refuse before accessing the target; no verified result. |
| Wrong secret, altered or truncated archive, unsupported format | Authentication/validation fails; no restored content accepted and no readiness. |
| Archive has traversal, absolute, duplicate, unexpected, missing, linked or special entries | Refuse extraction/verification; no access outside scratch and no readiness. |
| File count, measured file/total/encoded bytes exceed a bound, or 60 seconds elapse | Abort boundedly; no verified result. Exactly-at-limit inputs remain eligible. |
| Restore mismatch, offline validation failure, scratch cleanup failure, or output already exists | Fail without reporting ready or overwriting existing output. |
| Secret is a distinctive synthetic sentinel | It occurs in neither argv, environment, logs, evidence nor archive, and is not included as source content. |
| Earlier success followed by missing, stale, failed or mismatched attempt evidence | Current readiness is unavailable/false; no reuse of prior success. |

The future suite must exercise boundary and adversarial inputs and demonstrate
that its tests actually fail when the corresponding safeguard is removed.
Inspection of a contract is not a substitute for those tests.

## Production exclusions

Scheduling, key generation and custody, actual Auth/Share/stack-secret capture,
consistent live snapshots, remote or removable destinations, retention,
monitoring, production-size limits, crash durability, secure deletion, host
isolation and access control are not implemented or qualified. ADR 0015 also
requires a manual restore drill on other hardware before real client data, with
the original offline; cloning requires a distinct identity and enrolment. No
backup key may be included in its own archive, even when future archives contain
other stack secrets. No cutover, rollback or production readiness is provided.
