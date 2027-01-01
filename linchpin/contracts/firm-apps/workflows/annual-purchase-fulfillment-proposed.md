# Proposed licence purchase fulfillment

Status: Proposed. This design is not authorized for live operation. It follows
[ADR 0029](../../../../docs/adr/linchpin/0029-licence-sales.md). Earlier
owner decisions, with the ones that ADR 0029 replaces, are in
[§12](#12-owner-decisions-and-open-items).

This is part 1 of #306. It covers any offer. One-year Sign and Share is the
first offer type. The sales API in §4 does not exist yet. This document does not
authorize live payment processing, credentials, provider calls, real email or
any deployment.

## 1. Purchase flow

1. The buyer selects an offer. The sales front end asks for the province and
   refuses a sale outside the sales area.
2. The sales front end creates a Stripe Checkout Session for one server-side
   price, in payment mode. It never accepts a price or term from the browser.
3. Stripe sends the event to the sales front end, which verifies the signature.
4. The sales front end reads the Checkout Session from Stripe and does the
   checks in §2.
5. It calls the authority's **issue** operation with the offer ID and the
   Checkout Session ID as the purchase reference.
6. It saves the order with the code ID only, then sends the email.
7. The buyer enters the code in Linchpin Web. The authority binds the code to
   the deployment.

One purchase gives one code for each receipt type in the offer. The buyer does
not need the deployment ID to pay. Codes also work for manual sales, gifts and
recovery.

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

Status: deferred by ADR 0029. The first sales use codes. The mint route named
below is the current route, which §4 replaces.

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
staff PWA (`services/app`), which holds the credential on the server
for the deployment, so it never reaches a browser. Checkout from Admin
(part 1) is not built.

Renewal from Admin is the same flow: checkout with the bound digest, then
auto-redeem extends the term, then **Check for licence**. No code is shown.

## 2. Verification before issue

Issue a code only when all of these conditions are true:

- The Checkout Session ID is present and has the expected format.
- `mode` is `payment` and `payment_status` is `paid`.
- The session has one line item, with quantity one and a known price.
- That price belongs to one active offer.
- There is no discount.
- The currency and live or test mode match the server configuration.
- The amount before tax equals the offer price.
- The billing address is in the sales area.
- The payment has no full refund and no open dispute.

Read expected values from server configuration. Never take a price or term from
metadata, query parameters or the browser. If a condition fails on a paid
session, issue no code, save the order for operator review and record a
non-secret reason. Tell the buyer that the order is under review. Do not log
credentials, code values, signatures or full payment payloads.

The authority accepts no price, term or paid status from a caller.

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

The input shown above is the existing `LP2` derivation and does not change.
Other receipt types use their own prefix and include the offer item.

Delivery: send the code by email and show it on the order page. The order page
gets the code from the authority each time. The sales front end does not store
or log the plaintext code, and its administrators see only the code ID.

The sales front end owns event status. Two deliveries of one event, or two
events for one Checkout Session, give one order. The order records when its
email was sent, so a retry can send an email that was missed.

## 4. Private sales API

The authority has one signed route with three operations. It replaces
`POST /v1/bundle/mint`.

| Operation | Request | Result |
|---|---|---|
| Issue | Offer ID, purchase reference | One code and code ID for each receipt type, with its status |
| Cancel | Purchase reference | For each code: cancelled, already cancelled or used |
| Status | Purchase references | For each code: unused, used or cancelled, with the licence end date |

- **Signature:** `X-Linchpin-Signature` carries hex `HMAC-SHA-256` over the
  exact body, checked in constant time. The body names the operation, so a
  signed status request cannot be used as a cancel request. The secret is
  separate from the billing event secret and the code key.
- **Exposure:** the API has its own private listener. It is never on the public
  address.
- **Offers:** the authority reads a reviewed offer file. An unknown offer is
  refused. The same reference with a different offer returns 409.
- **Repeat:** each operation is safe to repeat. Issue after cancel returns the
  cancelled status and no code.
- **Cancel against activation:** both lock the same code row, so one wins. A
  used licence does not change.
- **Errors:** a missing or bad signature returns 401, an invalid body 400 and a
  store error 503. Logs contain only the error class and reason.

## 5. Crash and replay matrix

| Case | Required result |
|---|---|
| Authority unavailable | No order is saved. The event fails and Stripe retries it. |
| Crash after issue, before the order is saved | The retry gets the same code and saves one order. |
| Crash after the order is saved, before the email is sent | A retry sends the email. |
| Duplicate or concurrent events | One order and one set of codes. |
| Two buyers pay at the same time | Each payment gives its own order. |
| Refund arrives before the order | The refund is kept. The later order issues no code. |
| Refund at the same time as code entry | One wins. If the code was used, the case goes to operator review. |
| Authority unavailable during a refund | The refund event is retried until the authority answers. |
| Activation answer is lost | Activation again returns the current receipt. The term does not increase. |
| Event never arrives | The daily comparison with Stripe reports it. |

## 6. Refunds and disputes

An operator approves each refund. The window is 30 days from purchase. A later
refund is at the owner's discretion.

| Case | Result |
|---|---|
| Full refund, code unused | Cancel the code automatically. |
| Full refund, first purchase, code used | Operator review. The operator can run `bundle revoke`. |
| Full refund, renewal, code used | Operator review. Do not run `bundle revoke`, because it also removes paid terms. |
| Partial refund | The licence does not change. Notify the operator. |
| Dispute opened | Cancel an unused code. A used licence goes to operator review. |
| Dispute won | The operator issues a replacement if the code was cancelled. |

After a full refund on a used licence, the order page hides the code and says
that the seller will contact the buyer about the licence. An installed receipt
can work offline until its expiry.

## 7. Tax

Stripe Tax adds tax to the listed price. The check in §2 uses the amount before
tax. The owner confirms the tax treatment with the accountant before the first
real purchase.

## 8. Transfer

Moving a paid bundle to another deployment is an authority `bundle move`
operation. An operator verifies the request before running it. Do not add
self-service transfer. Do not let the purchaser choose an arbitrary binding
at checkout. Record the transfer in operator audit output without secrets.
The owner should confirm what term and purchase identity a move preserves.

## 9. Customer notices

- Send an order email with the code after issue. Report a failed email to the
  operator.
- Send renewal reminders 30 and 7 days before expiry, for the latest purchase
  only.
- Collect terms acceptance at checkout and record the accepted version. The
  wording is separate work.
- If a payment is received but the code is not ready, say that the payment was
  received and that the code will follow by email.

Real email needs separate authorization.

## 10. Operator recovery

- Lost code: re-derive it from the Checkout Session ID with the derivation
  key. If the key is unavailable, verify the purchase and issue a
  replacement under operator policy. The database stores only the hash.
- Wrong deployment redeemed the code: use `bundle move` after verification.
- Duplicate purchase: each payment gets its own code. Notify the operator when
  one buyer buys the same offer twice in 30 days.
- Operator review: show the order, reason, code ID, licence state and possible
  actions. Record who decided, what they did and when. Never show the code.
- Stuck event: inspect the sales front end's event status and the authority code row.
  Replay the verified event or clear an expired claim under operator
  procedure. The idempotent path must not create a second code or extend the
  term twice.
- Missing or corrupt code row: verify payment and the event record,
  then reconcile with an operator-issued code only under documented policy.

## 11. Synthetic qualification plan (part 2)

The items below record the coverage of the current `POST /v1/bundle/mint` route
for the first offer. Repeat them against the sales API. Also test each row of
§5 and §6, a private-listener check from outside, an unknown offer, a signed
request used for a different operation, and an offer with more than one receipt
type.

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

### Decided by the operator on 2026-12-24

[ADR 0029](../../../../docs/adr/linchpin/0029-licence-sales.md) records these
decisions. It replaces these items of the 2026-12-15 list:
manual code delivery, no refund webhooks, tax out of scope, and no rule for a
duplicate purchase. The other items stay in effect.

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
    Free at once on online services, and Sign returns to 10 sends per month.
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
  [ADR 0016](../../../../docs/adr/linchpin/0016-annual-licensing.md)
  Decision 6. linchpin-app holds one credential per deployment on the firm
  server. Every administrator uses it through `/app/admin`; no administrator
  device holds a copy.
- **Duplicate purchase.** Out of scope; no default is set. The owner will
  probably refund the second payment by hand.

### Still open

- Live billing go-live approval (§13).
- Terms acceptance wording and record retention.
- Effective term and audit record for `bundle move`.

## 13. Explicit boundary

This document authorizes no live payment processing, Stripe credentials,
provider calls, checkout sessions, webhook configuration, real email, code
minting or deployment. Do not deploy it as configured behavior. Part 2 is
synthetic qualification only unless a separate owner decision authorizes
live operation.
