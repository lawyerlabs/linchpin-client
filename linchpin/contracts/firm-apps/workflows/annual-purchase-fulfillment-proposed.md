# Proposed annual purchase fulfillment

Status: Proposed. This design is not authorized for live operation. Owner
decisions of 2026-12-15 are in [§12](#12-owner-decisions-and-open-items).

This is part 1 of #306. It designs fulfillment for the planned CAD $100 annual
Sign and Share bundle. The authority interfaces described here are planned in
#303 and do not yet exist. This document does not authorize live payment
processing, credentials, provider calls, real email or any deployment.

## 1. Purchase flow

Use the shared billing package and the accepted central ingress (ADR 002).

1. The product service creates a Checkout Session with
   `@lawtrepreneur/billing` `createCheckoutSession`.
2. Use `product: "linchpin-annual"`, `mode: "payment"`, `amountCents: 10000`,
   `currency: "cad"`, and a server-owned item name. Keep the success and
   cancel URLs server-side. Do not trust client-supplied price or term data.
3. Stripe sends the event to the shared `wh-listener` ingress. The ingress
   verifies the Stripe signature and routes by `metadata.product`.
4. The product handler passes the verified event to `processWebhookEvent`
   with the shared Postgres event store and its product-local fulfillment
   handler.
5. The fulfillment handler verifies the event, then mints a single-use
   bundle code bound to the Checkout Session ID.
6. The purchaser receives the code. The purchaser redeems it in Admin, and
   the authority's planned activation path binds the code to a deployment.

Every purchase mints a code. The code is the base mechanism: the purchaser
does not need to know the deployment ID at checkout, and the code works for
manual sales, gifts and recovery. When checkout starts from Admin, the
authority also redeems the code at once and Admin fetches the receipt, so the
customer copies nothing (section 1A). Both paths use the same redemption
function, so there is one issuance path into the issuer.

The authority owns activation and term math. Per #303, it will offer
`bundle code create` and `POST /v1/bundle/activate {deployment, code}`. A
retry with the same code returns the deployment's current LP2 receipt. After a later renewal, that is the
newer receipt, and the retry never extends the term. Activation uses a
per-deployment advisory lock and keeps revision monotonic. The term rule is
the anchor UTC day plus N years. Clamp February 29 to February 28 only in that
year. Expiry is 00:00Z after the paid-through day. An early renewal adds N+1;
a late renewal resets the anchor. The paid span is capped at five years.
Fulfillment does not compute this term.

## 1A. Direct delivery from Admin (owner decision 2026-12-15)

The owner chose both delivery paths. Direct delivery adds three parts.

1. **Checkout from Admin.** Admin starts checkout through an authorized
   product operation. The request carries the deployment ID and the SHA-256
   digest of a deployment fetch credential. Admin generates the credential
   (32 random bytes) and keeps it in OS-protected storage. Both values go into
   server-set Checkout metadata. The browser never supplies them.
2. **Auto-redeem.** After verification, the mint operation receives the
   optional deployment ID and credential digest. In one authority
   transaction it mints the code and redeems it for that deployment through
   the same function as `POST /v1/bundle/activate`. The grant stores the
   credential digest on first binding, as `licence_grants.token_hash` does
   today. If the grant is bound to another digest, or the deployment is
   revoked or moved, the mint still succeeds and the redemption does not
   happen. The purchaser then receives the code. A payment never disappears
   because of a binding problem.
3. **Fetch.** `POST /v1/bundle/receipt {deployment, credential}` returns the
   current stored LP2 receipt when SHA-256(credential) matches the bound
   digest in constant time. It returns one 403 for an unknown deployment, a
   wrong credential or no grant, so it reveals no grant status. It returns 409
   for a moved or revoked grant only after the credential matches. It is rate
   limited per client IP and per deployment and sends `Cache-Control:
   no-store`. It never issues or extends anything. Admin's **Check for
   licence** button calls it and applies the receipt to Sign and Share
   through the existing annual activation (#302).

A redeemed code also binds a digest. `POST /v1/bundle/activate` accepts an
optional `credential_sha256`. The first binding stores it. A later
redemption with a different digest is refused (409) and leaves the code
unused, matching `/v1/activate`. A redemption without a digest leaves
fetch unavailable for that deployment until an operator binds one.

Credential custody: the credential belongs to the Admin installation, not to
Sign or Share. A clone gets a new deployment ID and has no grant, so a copied
credential fetches nothing for it. A verified `bundle move` keeps the bound
digest. A lost credential falls back to codes, or an operator rebinds a new
digest after verification.

#311 implements binding, fetch and `bundle bind`. The fetch client is the
staff PWA (`services/linchpin-web`), which holds the credential on the server
for the deployment, so it never reaches a browser. Checkout from Admin
(part 1) is not built.

Renewal from Admin is the same flow: checkout with the bound digest, then
auto-redeem extends the term, then **Check for licence**. No code is shown.

## 2. Verification before minting

Verify all of these conditions before minting a code:

- `event.type` is `checkout.session.completed`.
- The Checkout Session ID is present and non-empty.
- `session.payment_status` is `paid`.
- `session.metadata.product` equals the configured product ID.
- `session.amount_total` equals `10000`.
- `session.currency` equals `cad`.

Read expected product, amount and currency from server configuration. Never
take price or term from metadata, query parameters or the browser. Reject
any mismatch. Record a non-secret reason, such as `unpaid` or
`wrong_amount`. Do not log credentials, code values, signatures or full
payment payloads. Do not mint and do not retry a terminal policy rejection.

The planned authority activation rejects a caller's claimed price, term or
paid status. Fulfillment must not pass those values.

## 3. Durable deduplication and code storage

Add a nullable unique `purchase_ref` column to the authority's `bundle_codes`
table. Store the Checkout Session ID there. Nullable uniqueness permits many
operator-issued codes with no `purchase_ref`.

Mint in one transaction:

1. Derive the code for the Checkout Session ID.
2. Store only its SHA-256 digest with `purchase_ref`.
3. Use `INSERT ... ON CONFLICT (purchase_ref) DO NOTHING`, then `SELECT` the
   row by `purchase_ref` in the same transaction.

Recommend HMAC derivation for the plaintext code. Compute
`HMAC-SHA-256(derivation_key, "linchpin-bundle-v1" || checkout_session_id)`.
Encode a fixed truncated value with the existing Crockford base32 code
format. Derive at least 100 random-equivalent bits. Store only the hash.

HMAC derivation keeps the "store hash only" rule. A replay re-derives the
same plaintext without storing a plaintext or an encrypted copy. A crash
between minting and marking the shared event complete therefore returns the
same code. Treat the derivation key as an operator secret. Keep old keys for
recovery, and version the derivation input if keys rotate. An encrypted stored
copy is a viable alternative, but it adds a stored secret and key-rotation
work.

Delivery: show the code on the Checkout success page from a server-side lookup
by Checkout Session ID. The page can re-derive the same code. Also send the
code by email when email is authorized. Until email is authorized, deliver by
an operator procedure. Do not store the plaintext for delivery.

The shared event store still owns event status. A replay after a local mint
conflict returns the existing code. A concurrent delivery returns
`in_progress`, which is a retryable response.

## 4. Internal mint handoff security

Recommend an authenticated internal endpoint `POST /v1/bundle/mint` in the
authority. The fulfillment handler sends the Checkout Session ID as
`purchase_ref` and the code digest. The code plaintext stays with the
fulfillment side for delivery.

Use the same HMAC scheme as `POST /v1/events`. The current handler reads the
raw body (maximum 8192 bytes) and verifies hex
`HMAC-SHA-256(secret, exact_body_bytes)` from `X-Linchpin-Signature` in
constant time. A new endpoint should use the same construction and strict
input checks. Recommend a separate secret for minting, such as
`LINCHPIN_BUNDLE_MINT_SECRET`, so compromise of one path does not open the
other. Do not reuse the billing event secret without a domain prefix.

The route must be reachable only on the private network or operator TLS
proxy. Do not expose it on the public origin. Reject missing or bad
signatures with 401, invalid bodies with 400, and store errors with 503.
Make the operation idempotent on `purchase_ref`. A repeat returns the same
code record, not a second code. Logs name only the error class and reason.
Never log the signature, digest, code or raw body.

## 5. Crash and replay matrix

| Case | State when fault occurs | Required result |
|---|---|---|
| Crash before mint | No `bundle_codes` row | Event is not complete. Retry verifies and mints once. |
| Crash after mint commit, before event complete | Code row exists, event open | Retry calls mint. Unique `purchase_ref` preserves one row. Handler re-derives the same code. |
| Duplicate event delivery after complete | Code row exists, event processed | Shared store returns `already_processed`. No mint. |
| Concurrent delivery | One worker owns the event | Other worker gets `in_progress` and retries. One code row exists. |
| Two events for one Checkout Session | Different event IDs, same session | Unique `purchase_ref` allows one code. Both paths derive the same code. |
| Out-of-order non-purchase events | Refund or unrelated event arrives early | Do not mint for a non-`checkout.session.completed` event. Hold for operator review if needed. |
| Auto-redeem binding conflict | Grant bound to another digest | Code is minted and not redeemed. Purchaser receives the code. |
| Crash after auto-redeem, before event complete | Code redeemed, event open | Retry returns the existing code row. Redemption retry returns the deployment's current receipt. Term is not extended twice. |
| Fetch after lost response | Receipt stored | Fetch returns the deployment's current receipt. Applying it again is an exact retry in Sign and Share. |
| Refund before redemption | Code exists, unused | Proposal: revoke the code. See open decisions. |
| Refund after redemption | Receipt installed offline | Proposal: no automatic revocation. Operator handles fraud or chargeback. |

## 6. Refunds

Owner decision (2026-12-15): refunds are manual. See [§12](#12-owner-decisions-and-open-items).
The proposal below matches it.

Proposal:

- Refund before redemption revokes the unredeemed code. A later redemption
  fails at the authority.
- Refund after redemption does not automatically revoke the installed
  receipt. The receipt works offline until its paid expiry. Immediate remote
  revocation is not possible while a deployment is offline.
- For fraud or chargeback, an operator can use a proposed `bundle revoke`
  command to block renewal. State its offline limit truthfully.

## 7. Tax

Owner decision (2026-12-15): tax is out of scope for this contract. See
[§12](#12-owner-decisions-and-open-items).

The design does not hardcode tax. The owner and accountant must choose
between Stripe Tax and a fixed tax-inclusive CAD $100 price. Confirm GST/HST
treatment for Canadian SaaS sales and any provincial rules.

If tax is added later, keep the base product amount distinct from tax. The
`amountCents: 10000` verification rule applies only to the approved price
model. Update this contract before changing the expected total.

## 8. Transfer

Moving a paid bundle to another deployment is an authority `bundle move`
operation. An operator verifies the request before running it. Do not add
self-service transfer. Do not let the purchaser choose an arbitrary binding
at checkout. Record the transfer in operator audit output without secrets.
The owner should confirm what term and purchase identity a move preserves.

## 9. Customer notices

All customer notices are future work. None is authorized now.

- Send a receipt email after verified purchase.
- Send a renewal reminder before expiry. This needs authorized email and a
  delivery decision.
- Collect terms acceptance at checkout and record which version was accepted.
  This needs approved wording and a consent record decision.
- Until email is authorized, use operator delivery for the code and receipt.

## 10. Operator recovery

- Lost code: re-derive it from the Checkout Session ID with the derivation
  key. If the key is unavailable, verify the purchase and issue a
  replacement under operator policy. The database stores only the hash.
- Wrong deployment redeemed the code: use `bundle move` after verification.
- Duplicate purchase: out of scope; no default is set (§12). The owner will
  probably refund the second payment by hand.
- Stuck event: inspect the shared event status and the authority code row.
  Replay the verified event or clear an expired claim under operator
  procedure. The idempotent path must not create a second code or extend the
  term twice.
- Missing or corrupt code row: verify payment and the shared event record,
  then reconcile with an operator-issued code only under documented policy.

## 11. Synthetic qualification plan (part 2)

Part 2 should implement these checks with stub Stripe events and temporary
storage. Use no live Stripe calls, secrets or email.

1. Verify a paid `checkout.session.completed` event with product
   `linchpin-annual`, amount `10000`, currency `cad` mints one code.
2. Replay the same event N times. Assert one `bundle_codes` row, one
   `purchase_ref`, and the same derived plaintext each time.
   **Part 2 coverage:** authority mint replay with the same `purchase_ref`
   returns one row and the same code; product event handling remains open.
3. Inject a crash after the mint commit and before shared event completion.
   Replay and assert one code and the same plaintext.
   **Part 2 coverage:** lost-response replay after the mint commit returns the
   same code; shared event completion remains open.
4. Deliver concurrently. Assert one worker wins and the other sees
   `in_progress` or the existing code, with no duplicate.
   **Part 2 coverage:** concurrent mint calls for one `purchase_ref` create one
   row and one auto-redeemed revision; shared-store `in_progress` remains open.
5. Deliver wrong event type, unpaid status, wrong product, wrong amount and
   wrong currency. Assert no code is minted and a non-secret reason is logged.
6. Call `POST /v1/bundle/mint` with missing, bad and valid signatures, and
   with oversized or invalid bodies. Assert the specified status codes.
   **Part 2 coverage:** valid, missing, malformed and wrong signatures, plus
   malformed, invalid and oversized bodies, are tested.
7. Assert logs exclude code values, signatures, hashes, credentials and raw
   webhook bodies.
8. With a deployment ID and digest, assert one auto-redemption, one
   revision and a fetchable receipt. Replay and assert the revision does not
   change. With a conflicting digest, assert the code is minted and left
   unredeemed.
   **Part 2 coverage:** auto-redeem, revision-stable replay and revoked or
   ceiling `redeemed:false` are tested. #311 tests digest binding on mint,
   fetch after auto-redeem, and a conflicting digest left unredeemed.
9. Fetch with the right credential, a wrong credential and an unknown
   deployment. Assert the receipt, then one indistinguishable 403.
   **#311 coverage:** integration tests and `qualify-local.sh` cover the
   right credential, a wrong credential, an unknown deployment and an
   unbound grant; move, revoke, renewal and `bundle bind` are also tested.
10. Prove that redeeming a minted code through the planned authority path
   yields one LP2 receipt, and a retry returns the deployment's current receipt
   without extending the term (A -> B -> A returns B's receipt).
   **Part 2 coverage:** a minted code auto-redeems to one LP2 receipt, and
   activation retries return the current receipt; A -> B -> A is tested.

Items 1, 5 and 7 need the product webhook handler.

Acceptance criteria: each verified purchase yields exactly one bundle code.
Crash, retry and concurrent delivery never duplicate codes or extend a term
twice. Rejected events never mint. Recovery reproduces the same code from
the session ID while the key is held. All stored codes remain hash-only.

## 12. Owner decisions and open items

### Decided by the owner on 2026-12-15

Launch is operated by hand. These decisions need no new code.

- **Refunds.** The owner approves and issues each refund by hand in Stripe.
  The product handler implements no refund webhooks. The window is 30 days
  from purchase; a later refund is at the owner's discretion.
  - Before redemption: run `bundle code revoke <id>`. A later redemption of
    that code fails.
  - After redemption of a first purchase: run `bundle revoke <deployment>`.
    Renewals and receipt fetch stop (fetch returns 409). An installed receipt
    stays valid offline until its expiry.
  - **Warning:** `bundle revoke` revokes the whole grant, not only the
    refunded year. With the firm credential check (`/v1/firm/check`, #327),
    a revoked grant is refused on the next call, so the firm falls back to
    Free at once on online services, and Sign returns to 5 sends per month.
    If the refunded purchase was an early renewal (N+1), revoking also takes
    the year the firm already paid for.
  - After redemption of a renewal: refund only; do not run `bundle revoke`.
    The firm keeps the extra year. No command removes one year.
- **Tax.** Out of scope for this contract. The owner and the owner's
  accountant decide tax outside it. The `amountCents: 10000` rule (§7) stays
  on the base price until this contract is updated.
- **Email.** At launch the owner delivers each code by hand from the operator
  output. Automated purchase email and renewal reminders come later, through
  the authority's existing provider (Brevo SMTP), after separate approval.
- **Code key custody.** The owner holds `LINCHPIN_LICENSING_BUNDLE_CODE_KEY`
  in the authority's secret store. If it is lost or leaks, the owner
  generates a new key and reissues codes for affected purchases by hand with
  `bundle code create`. (`bundle bind` only rebinds the credential digest on
  an active grant; it issues no code.) After a key change, a mint replay for an older purchase returns 409
  and no code; that purchase is reissued by hand.
- **Mint secret.** `LINCHPIN_BILLING_MINT_SECRET` stays separate from the code
  key, as built.
- **Fetch credential with several administrators.** Closed by
  [ADR 0016](../../../../docs/adr/linchpin-dev/0016-annual-licensing.md)
  Decision 6. linchpin-web holds one credential per deployment on the firm
  server. Every administrator uses it through `/app/admin`; no administrator
  device holds a copy.
- **Duplicate purchase.** Out of scope; no default is set. The owner will
  probably refund the second payment by hand.

### Still open

- Live billing go-live approval (§13).
- Terms acceptance wording, display and record retention.
- Success page display policy for the code, including replay visibility.
- Effective term and audit record for `bundle move`.
- Whether the product handler is deployed by the product service or another
  approved component.

## 13. Explicit boundary

This document authorizes no live payment processing, Stripe credentials,
provider calls, checkout sessions, webhook configuration, real email, code
minting or deployment. Do not deploy it as configured behavior. Part 2 is
synthetic qualification only unless a separate owner decision authorizes
live operation.
