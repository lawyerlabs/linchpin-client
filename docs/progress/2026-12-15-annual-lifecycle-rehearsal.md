# Annual Sign and Share lifecycle rehearsal (#305)

Local, synthetic rehearsal of the annual bundle lifecycle across the licensing
authority, Share and Signing. No live payment, provider, email or hosted service.

## What ran

`ee/services/licensing/scripts/rehearse-annual-lifecycle.sh` (19 passed, 0 failed):

- Starts a throwaway `postgres:17-alpine` on `127.0.0.1` and the authority with a
  synthetic `lp2-rehearsal` key. Removes the container on exit.
- Authority over HTTP: first activation (LP2 receipt), exact retry (same receipt,
  revision 1), early renewal (revision 2, later expiry), `bundle move` to a second
  deployment, renewal of the moved-away deployment refused (409), `bundle revoke`
  then renewal refused (409).
- Writes the real receipts and public key to a mode-600 temp fixture outside Git
  and runs the two consumer tests against it. Codes, receipts and seeds are not
  printed.

Consumer tests (skip when `LINCHPIN_ANNUAL_LIFECYCLE_FIXTURE` is unset, so CI is unchanged):

- Signing `TestAnnualBundleLifecycle` (`services/signing/plan_annual_lifecycle_test.go`)
  and Share `annual_bundle_lifecycle` (`services/share/tests/it/annual_lifecycle.rs`)
  assert, through the existing plan store and clock seams: activation is paid with
  the authority's expiry; exact retry changes nothing; renewal raises the revision
  and extends expiry; the older receipt is refused; past expiry the plan falls back
  (Signing: Free; Share: Expired, which applies the Free allowance); the receipt is
  refused for a clone deployment ID; the moved receipt activates only the new
  deployment. Signing also checks the installed receipt stays paid offline after
  the authority-side revoke.

Other checks: `gofmt -l`, `go vet ./...`, `go test -count=1 ./...` in
`services/signing`; `cargo fmt --all --check`,
`cargo clippy -p linchpin-share-server --all-targets --locked -D warnings`,
`cargo test -p linchpin-share-server --locked`.

## Gaps

- Consumers are exercised at the store layer, not through their running HTTP
  plan-management routes.
- Admin is not in the rehearsal: it requires trusted HTTPS and that rule stays.
  The `--fixture partial-bundle` path is covered by #302 tests.
- Expiry uses clock seams, not wall time.
- Not run on Windows or macOS. No hosted test, purchase or real fulfilment.
