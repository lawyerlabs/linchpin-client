# #324 firm mail relay

- Licensing gains `POST /v1/firm/mail` (ADR 0015 §5): a firm stack sends one of Auth's three notices as fields,
  authenticated by its #311 credential. The authority renders the fixed text and sends through its SMTP account, so
  it is not an open relay. Revoked, moved, expired and wrong credentials get one 403.
- `cmd/firm-sendmail`: Auth `email_delivery.executable` for the firm image. Parses Auth's exact notice shapes,
  refuses anything else, posts fields only, exits non-zero unless the authority answers 204.
- Checks: `gofmt -l .` empty, `go vet ./...` with and without `-tags integration`, `go test -count=1 ./...`,
  `go test -tags integration -count=1 ./...` against a temporary PostgreSQL container. Fake SMTP and stub endpoint.
- Not run: real SMTP, Auth invoking the program, the firm image. Brevo terms for firm mail not checked.
  Fixtures copy `services/auth/src/mail.rs` text by hand; a change there must update them.
- Update (enrolment, ADR 0015 §4): mail now needs a live enrolment, Free or Paid. A revoked enrolment
  (`licensing firm revoke`) gets the single 403; grant expiry or revocation no longer stops mail.
