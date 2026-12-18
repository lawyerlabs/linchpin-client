# Plan and usage acceptance checkpoint

This is partial evidence for #250. The qualification runs used temporary
service state, synthetic data and stub providers.

| Gate | Local result |
| --- | --- |
| Share sixth publication | Passed on the #248 service slice at `5174d0e2e`. The actual Share HTTP router exercised concurrent SQLite connections, separate senders, idempotent replay, failed publication rollback, restart and UTC rollover. |
| Share activation, expiry and recovery | Passed on the #247/#248 stack. Signed synthetic Paid coverage expires to Free without erasing the month's usage. The additional snapshot test copied a quiescent schema-4 database and ciphertext, retained existing recipient access, and refused a sixth publication. |
| Sign sixth send, replay and uncertainty | Five targeted race-enabled tests passed on the Sign owner's isolated candidate `a11db4f5c`. These cover shared allowance across callers and paths, acceptance month, concurrent admission, restart recovery and persistence failure leaving an uncertain block. |
| Shared identity, same deployment, and actual Admin admission | Blocked. The Sign candidate is not on the integration branch, and the delegated management admission described by ADR 0013 is not available in the merged Auth service. The two service results above are independent. |
| Reconciliation, real installs and platform proof | Later-reconciled accepted Sign accounting is reserved to #79. No live provider, real licence credential, hosted Windows/macOS job or human screen-reader session was used. |

The local service commands were `cargo test --locked --offline -p
linchpin-share-server --test it` for the Share integration suite and a scoped
`go test -race -count=1 -run` on the five Sign candidate cases. This does
not qualify a mixed deployment or authorize rollout.
