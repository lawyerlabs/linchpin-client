# Credential store qualification harness

Drives the real Windows credential-store code with a stub transport (no network) for the checklist in
`linchpin/contracts/firm-apps/windows-credential-store.md`. Use synthetic deployments only, for example
`01234567-89ab-cdef-0123-456789abcdef`. Credential bytes are never printed; only SHA-256 hex digests.

## Build (on Windows)

```
cargo build --release -p linchpin-firm-setup --features windows-pilot --example credential_store_qualify --bin linchpin-provision-credential-store
```

## Commands

`credential_store_qualify.exe <command>`:

- `diagnose`
- `enrol <deployment> <accept|deny|unavailable|server-error>`
- `stage-then-exit <deployment>` stages, prints the digest, exits 5 before any transport.
- `accept-then-exit <deployment>` exits 6 after the stub authority accepted, before the response returns.
- `digest <deployment>` prints `pending:` and `usable:` digests (or `none`) without staging.
- `read-usable` prints the digest from the verified reader.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success (`ok`, `enrolled`, digests printed) |
| 1 | Built without Windows and `windows-pilot` |
| 2 | Usage error |
| 3 | `diagnose` found a problem |
| 4 | Enrolment or staging error |
| 5 | `stage-then-exit` interruption after staging |
| 6 | `accept-then-exit` interruption after acceptance |
| 7 | `digest` or `read-usable` error |
| 8 | Stub saw an unexpected request shape |

## Running the matrix over SSH

`run-over-ssh.sh` runs every check that needs no reboot from a Linux workstation against a disposable Windows host.
Administrator steps use key authentication; standard-user steps log in directly as each test account by password, so
no process-launch workaround is involved. It refuses to start if `C:\ProgramData\Linchpin` already exists, restores
each tamper before the next, and prints digests only.

```
QUAL_HOST=<host> QUAL_ADMIN_USER=<admin> QUAL_PW_DIR=<dir holding lp-enrol.pw and lp-other.pw> \
QUAL_BUILD_DIR='C:\Users\<admin>\lp-qual\target\release' QUAL_COMMIT=<sha> QUAL_RESULTS=results.txt \
  deploy/firm/windows/qualify/run-over-ssh.sh
```

Keep the password files outside the repository with mode 600. The restart check is manual: with the store enrolled,
record `digest`, restart Windows, then confirm `diagnose` is `ok`, the digests are unchanged, and a same-name
replacement of the leaf is refused with `AnchorMismatch`. The `chain` subcommand prints the unclassified layout error
(names and OS statuses only) when `diagnose` reports `Other`.
