# #325 signing firm mode

- `SIGNING_FIRMS_CONFIG` runs one signing process for many firm stacks (ADR 0015 §4). Each request carries the
  firm's #311 deployment credential, deployment ID and Auth user ID; licensing `POST /v1/firm/check` (#323) admits
  it before the body is read.
- Per firm: Documenso team and token, state directory, journal, uncertain-send markers, allowance and send gate.
  The single-firm handler and the firm handler share `newEnv`, `nativeGet` and `nativePost`, so the no-upload-
  before-Send, snapshot binding and unknown-outcome safeguards are unchanged.
- Checks: `gofmt -l .` empty, `go vet ./...`, `go test -count=1 ./...`. Mutations (all firms mapped to one
  tenant; a 403 from licensing treated as allowed) make the firm tests fail.
- Not run: live Documenso, live licensing, staff-web as caller (not written yet), TLS proxy.
- Open: firm mode applies the free five-per-month allowance; whether an active annual grant should lift it
  (`sign.unlimited_sends`) is not decided.
- Update (enrolment, ADR 0015 §4): `/v1/firm/check` now answers with the firm's plan. Firm mode admits an enrolled
  firm at Free (five accepted sends per UTC month) or Paid (no cap until `expires_at`); a lapsed Paid plan falls back
  to Free. A plan that is not exactly `free` or `paid` with an expiry refuses as unavailable. Mutation: ignoring
  `paidUntil` fails `TestFirmModePaidPlanFromLicensingLiftsCap`.
