# Sign completion lifecycle: browser surface and poller tests

Date: 2026-07-14. Branch `feat/sign-completion` (from `dev` after #129).

## Done

- Poller integration tests (`services/app/src/sign_poller.rs`): sequential
  invitations follow earlier signatures exactly once, `NotYourTurn` is not a
  failure, recipient mismatch sends nothing, completion files artifacts and
  sends each completed copy once, artifact hash mismatch files nothing and
  keeps `Completed`, decline closes and sends one owner notice. Record-store
  tests cover incomplete records and delete auditing.
- Status replies for lifecycle states (`Accepted` through `Filed`) now carry
  the `lifecycle` object from `docs/specs/sign-completion-lifecycle.md`,
  built from local state only. `in_progress` / `completed` / `filed` /
  `declined` / `expired` / `cancelled` are first-class statuses.
- Completed-copy and owner-notice resends implemented on
  `POST /app/sign/api/drafts/{id}/invitations` (the `not_implemented` stub is
  gone), with ledger duplicate guard, reserve-before-send, and filed-record
  attachment for completed copies.
- Browser: status check renders the lifecycle (per-signer state and
  invitation state, attention flag); filed records can be listed, downloaded
  (signed PDF), and deleted with confirmation; a filed request offers a
  confirmed completed-copy resend to the owner.

## Still open (not in this PR)

- Hosted contract (signer status, turn checks, artifacts) lives in
  `linchpin-ops`; the poller's hosted reads are stubs until that lands.
- Staging qualification (PR 9) and the feature page / PWA spec (PR 10) are
  separate work.
- Sequential signing remains gated at Send only (#129); the poller is
  unchanged.

## Checks

- `cargo test -p linchpin-app --lib` (poller, record store, router lifecycle
  and resend parsing) and `cargo test -p linchpin-app-sign-module --lib`.
- `cargo check -p linchpin-app-sign-module --target wasm32-unknown-unknown`.
