# 2026-12-15 — Licensing authority import qualification

Issue #304. Worktree `304-qualify-licensing`, branch
`chore/304-qualify-licensing-import`. All runs used synthetic keys, data and a
local temporary PostgreSQL container; no real SMTP, hosted service calls or
credentials were used.

## Versions

- Go: `go1.26.10 linux/amd64` selected with `GOTOOLCHAIN=auto` (the module
  requires `go 1.26.10`; the local toolchain is `go1.26.8`).
- PostgreSQL image: `postgres:17-alpine`, image ID
  `sha256:742f40ea20b9ff2ff31db5458d127452988a2164df9e17441e191f3b72252193`.
- Docker server: `29.9.3`.

## Step 1 — Provenance check

Commands (from the worktree):

```bash
git -C ~/sites/shared ls-tree -r 9f08570dd81e2a9f9b26d55e33935c9af82f53da layer-licence/
git ls-tree -r HEAD ee/services/licensing/
```

Compared blob hashes path-by-path after stripping the differing prefixes:
byte-identical: 30 of 30 files. No differences.

## Step 2 — Source of truth and licence disposition

Committed as `733b4da74` (`docs(licensing): record canonical source and licence
disposition`). `ee/services/IMPORTS.md` now records the provenance result, the
2026-12-15 owner decision that `ee/services/licensing/` is canonical and
`lawyerlabs/shared` `layer-licence/` is frozen at `9f08570dd81e2a9f9b26d55e33935c9af82f53da`
with no two-way sync, the licence disposition (LawyerLabs-operated service;
`ee/LICENSE` section 6 module grant does not apply), the retained Go module
path naming artifact, and direct dependency licences verified from the Go
module cache. `ee/README.md` now points to `services/licensing/` and
`services/IMPORTS.md`.

## Step 3 — Tests against a temporary PostgreSQL

From `ee/services/licensing/`:

```bash
GOTOOLCHAIN=auto go vet ./...
GOTOOLCHAIN=auto go test -count=1 ./...
docker run -d --rm --name lp304-pg -e POSTGRES_PASSWORD=synthetic -p 127.0.0.1:0:5432 postgres:17-alpine
DATABASE_URL=postgres://postgres:synthetic@127.0.0.1:<port>/postgres?sslmode=disable \
  GOTOOLCHAIN=auto go test -tags integration -count=1 -v ./...
```

Results:

- `go vet ./...`: passed (exit 0, no output).
- `go test -count=1 ./...`: passed (exit 0).
  - `cmd/licensing`: ok `0.086s`
  - `deploy`: ok `0.008s`
  - `internal/clientip`: ok `0.005s`
  - `internal/mailer`: no test files
- Integration tests with `-tags integration`: passed (exit 0). 26 top-level
  tests passed, 0 failed; packages `cmd/licensing`, `deploy`,
  `internal/clientip` ok; `internal/mailer` has no test files. The temporary
  container was removed after the run.

## Step 4 — Repeatable local qualification rehearsal

Committed as `4000fca97` (`test(licensing): add repeatable local qualification
rehearsal`). New script: `ee/services/licensing/scripts/qualify-local.sh`. It
uses a temporary `postgres:17-alpine` container, random local ports, a
synthetic signing key and synthetic credentials, leaves SMTP unset, and traps
cleanup of the server and container.

Command (from `ee/services/licensing/`):

```bash
./scripts/qualify-local.sh
```

Result: exit 0, 27 passed, 0 failed. Checks covered: temporary container
startup and readiness; binary build; `licensing keygen`; fresh-database server
startup and `/health`; all six tables via `psql` (`licence_grants`,
`email_codes`, `unlock_leads`, `code_apps`, `code_leads`,
`activation_codes`); activation code creation; `/v1/activate` returning 204;
server restart with grant persistence; `scripts/db-backup.sh` and
`sha256sum -c`; restore into a second database with `pg_restore`; server
startup on the restored database; grant presence; and the same activation
request returning 204 idempotently.

## Not verified

- No real SMTP/Brevo email sending, unlock flow, or external network call was
  exercised.
- No real signing seed, billing secret, database credentials, hosted service,
  Cloudflare Tunnel/proxy, or release image build (`deploy/Dockerfile`) was
  exercised.
- Annual Sign/Share LP2 issuance and product integration (remaining-work item
  2) were not touched.
- The freeze notice in `lawyerlabs/shared` is still outstanding.
- No `third-party-notices-go.sh` release-notice run was performed.
- The rehearsal covers one sequential activation and retry, not concurrent
  activation, expiry, or rate-limit boundary behaviour.
