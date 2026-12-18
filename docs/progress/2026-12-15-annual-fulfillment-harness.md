# 2026-12-15 — Annual bundle fulfillment harness

Issue #306 part 2, branch `feat/306-fulfillment-harness`, based on
`origin/feat/303-annual-bundle-issuance` (`d558d69f8`) with
`docs/306-purchase-fulfillment` merged. All runs used synthetic keys, data and
temporary PostgreSQL containers; no real payment provider, email, credentials
or deployment was used.

## Implemented

- `bundle_codes.purchase_ref text UNIQUE` is nullable and added with
  `ALTER TABLE ... IF NOT EXISTS` in the authority schema.
- Signed internal `POST /v1/bundle/mint` accepts `{purchase_ref, deployment?,
  credential_sha256?}` and reuses the `/v1/events` HMAC verification scheme
  with `LINCHPIN_BILLING_MINT_SECRET`. Missing secret or code key returns 503.
- `LINCHPIN_LICENSING_BUNDLE_CODE_KEY` derives the code as HMAC-SHA-256 of
  `"linchpin-bundle-v1\0" + purchase_ref` (domain-separated, per the design) in the activation-code format. Only the code hash is stored.
  A replay with the same `purchase_ref` returns the same `code_id` and code
  and inserts no row.
- When `deployment` is present, minting and bundle redemption run in one
  transaction through one refactored redemption function. Revoked/moved
  grants and the five-year ceiling still commit the code with
  `redeemed:false`. Replay returns the same receipt without raising revision.
- `credential_sha256` is accepted and left unused for #311, with a `// #311`
  comment. No fetch endpoint or digest binding was added.
- Docs updated: endpoint and environment rows in
  `docs/licensing-authority.md`, and part 2 coverage marks in section 11 of
  the design doc.

## Checks run (from `ee/services/licensing/`)

- `gofmt -l .`: no output.
- `GOTOOLCHAIN=auto go vet ./...`: passed, exit 0.
- `GOTOOLCHAIN=auto go vet -tags integration ./...`: passed, exit 0.
- `GOTOOLCHAIN=auto go test -count=1 ./...`: passed, exit 0.
- Integration tests against a temporary `postgres:17-alpine` container
  (`DATABASE_URL=postgres://postgres:synthetic@127.0.0.1:<port>/postgres?sslmode=disable`
  and `GOTOOLCHAIN=auto go test -tags integration -count=1 ./...`): passed,
  exit 0. Seven new authority-level tests cover mint replay and lost-response
  replay, auto-redeem plus revision-stable replay, revoked grant and ceiling
  soft failures, bad/missing signatures and invalid/oversized bodies, unset
  secrets returning 503, and concurrent mints of one `purchase_ref`.
- `TMPDIR=/mnt/seagate/romeshh/tmp/opencode GOTOOLCHAIN=auto ./scripts/qualify-local.sh`:
  passed, `Summary: 34 passed, 0 failed`.

## Not done

- No Stripe Checkout or webhook handling, no `wh-listener` product route or
  shared `billing.stripe_events` processing, no event payload verification
  for product, amount, currency or paid status, no product-local fulfillment
  service, and no email delivery.
- No live keys, credential signing seeds, payment-provider calls, hosted
  service, real SMTP or deployment.
- No credential digest storage/binding and no `POST /v1/bundle/receipt` fetch
  endpoint; those remain #311.
- No change to #303 activation term behavior beyond extracting the
  transaction-scoped redemption function.
