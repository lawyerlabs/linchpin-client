# ADR 0029: Licence sales

**Status:** Accepted by the operator on 2026-12-24. Not implemented. It
authorizes no live payment, credential, real email, licence issue or deployment.

Amends [ADR 0016](0016-annual-licensing.md) decisions 1 and 5. Replaces the
planned purchase service in the
[fulfillment contract](../../../linchpin/contracts/firm-apps/workflows/annual-purchase-fulfillment-proposed.md).
Builds on [ADR 0019](0019-per-module-entitlements.md).

## Context

An operator issues and delivers each paid licence by hand. The fulfillment
contract planned a purchase service for one product at one price. That service
was not built. Linchpin now has more than one paid module, and each module can
have its own price and term.

## Decision

1. **One issuer.** The licensing authority stays the only issuer of codes and
   receipts. It owns products and terms. Products still verify signed receipts
   as ADRs 0016 and 0019 specify.
2. **Sales front end.** A reduced copy of Keypost (MIT) takes orders, sends
   email and shows orders. LawyerLabs owns and maintains the copy. It replaces
   `@lawtrepreneur/billing` and `wh-listener` for licence sales. Its own licence
   system, subscriptions, billing portal, file delivery, importer and outgoing
   webhooks are removed.
3. **Offers.** An offer names one or more modules and their terms. An offer ID
   never changes meaning. The sales front end owns the price. It sends the
   authority an offer ID and a purchase reference, and never a price or term.
   The authority refuses an unknown offer. The CAD $100 price in ADR 0016
   decision 1 becomes one offer, not a fixed rule.
4. **Sales API.** The authority has one signed, private API with three
   operations: issue, cancel and status. The signed body names the operation.
   Each operation is safe to repeat. The API has its own listener and is never
   on the public address. It replaces `POST /v1/bundle/mint`.
5. **Codes.** One purchase gives one code for each receipt type in its offer.
   This amends ADR 0016 decision 5, which gives one code for each purchase. The
   authority stores only the hash. The buyer gets the code by email and on the
   order page. The sales front end stores only the code ID, and its
   administrators see only that ID.
6. **Order of work.** The code is issued before the order is saved. If the
   authority is unavailable, no order is saved and the payment event is retried.
   A repeated event gives the same order and the same code.
7. **Payment check.** A code is issued only for a paid, one-time purchase of
   one known offer, quantity one, with the expected currency, payment mode and
   pre-tax amount. Any other result issues no code and goes to operator review.
8. **Refunds and disputes.** A full refund or a dispute cancels an unused code.
   The sales API never changes a used licence. That case goes to operator
   review. A partial refund changes no licence.
9. **Renewal.** A renewal is a new purchase. There is no card subscription.
   Buyers get reminders 30 and 7 days before expiry, for the latest purchase
   only.
10. **Sales limits at launch.** Prices are in CAD, with tax added. Buyers are in
    Canada, outside Quebec. There are no discount codes. A special price is a
    separate offer.
11. **Go-live.** Five stages need separate written operator approval: test mode,
    security review, host and restore, real purchase and refund, and open sales.
    One setting closes checkout. Refunds, order pages and activation continue
    when checkout is closed.

## Consequences

- Sign and Share (`LP2`) is the first offer type. `LM1` modules come next, then
  products that use `LP1`. `LM1` codes first need a code ID, cancellation, and
  issue before the firm is known.
- `LP2` codes stay one year each. A Sign and Share offer for more years is
  refused until the authority supports it.
- A refund cannot remove one paid year from a used licence. An operator decides
  each case.
- An installed receipt still works offline until it expires (ADR 0016).
- LawyerLabs must supply security updates for its copy of Keypost.
- Checkout from the staff app stays deferred. The buyer enters a code.
- Terms of sale and the privacy notice are separate work. The operator confirms
  that they are ready before the first real purchase.

## Alternatives considered

- **Keep the planned purchase service.** It covered one product and one price,
  and still needed order pages, refunds and administration.
- **Use Keypost's own licence keys.** Products cannot verify them offline, and
  there would be two issuers.
- **Replace the licensing authority.** Installed products verify its signed
  receipts.
