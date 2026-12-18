# #323 firm enrolment and credential check

- Licensing gains `POST /v1/firm/enrol` and `POST /v1/firm/check` (ADR 0015 §4). The setup app enrols a deployment
  with Free status by its #311 credential (digest only); no Linchpin code, rate-limited per client IP and globally.
- The check (bearer app key) returns the firm's plan: `paid` with `expires_at` while a bundle grant bound to the same
  credential is active, otherwise `free`. One 403 for unknown, wrong credential and revoked enrolment, so
  `licensing firm revoke` applies on the next call. `bundle move` moves only the grant; enrolment stays per deployment.
- Checks: `gofmt -l .` empty, `go vet ./...` (with and without `-tags integration`), `go test -count=1 ./...`,
  `go test -tags integration -count=1 ./...` against a temporary PostgreSQL container. Synthetic data only.
- Mutation: ignoring a revoked enrolment fails
  `TestFirmCheckGatesOnEnrolmentAndReturnsPlan`.
- Not run: a deployed authority, a real firm stack or any signing caller.
