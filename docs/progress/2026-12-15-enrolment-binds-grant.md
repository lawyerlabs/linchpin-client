# Enrolment fixes the grant digest (ADR 0016 Decision 6)

- Bundle activation and mint read the deployment's live firm enrolment. A different `credential_sha256` is refused
  with 409 `credential mismatch` and the code stays unused; no digest binds the enrolled one. Before, a first
  purchase could bind any digest, so `/v1/firm/check` stayed `free` after payment.
- `bundle bind` replaces the digest on the grant and the live enrolment in one transaction, so a rebind no longer
  makes `/v1/firm/check` refuse the new credential.
- A deployment that is not enrolled keeps the #311 rule (first digest sent binds).
- Docs: ADR 0016 Decision 6 and Consequences, `licensing-authority.md`, `deploy/staff-web/README.md` (the setup app
  enrols staff-web's `licence.credential_file`).
- Checks: `gofmt -l .` empty, `go vet -tags integration ./...`, `go test ./...`, `go test -tags integration
  -count=1 ./...` against a temporary PostgreSQL container. Synthetic data only.
- Mutation: with the old `bundle.go`, `TestBundleActivateAttachesToEnrolment` fails (wrong digest accepted).
- Not run: a deployed authority, a setup app, or staff-web against a live authority.
