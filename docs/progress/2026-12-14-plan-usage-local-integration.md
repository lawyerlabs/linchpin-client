# Plan & usage local integration evidence

The contract and LP1 verifier landed in PRs #252 and #253. This rehearsal used
the unpublished Auth, Share, and Admin stack at `1f9b0ec13` and the unpublished
Sign journal integration at `3220cd539`, based on the Sign owner's
`a11db4f5c` candidate. Commercial deployment IDs, signing keys, account
addresses, mail and service state were generated for the run.

| Gate | Local result |
| --- | --- |
| Shared admission over HTTPS | Passed with actual Auth and both service binaries. Audience mismatch, regular staff and revoked devices were denied. Share's public origin returned 404 for plan management. The two products used distinct admission installation IDs and the same commercial deployment UUID. |
| Admin | Passed using the native credential flow, an isolated Secret Service and a stub browser launcher that completed the real Auth consent and callback protocol. Headless usage, receipt activation, and partial outage were verified. The surviving product's data remained available after revoking Share's service credential. |
| Share usage | The real Share CLI published five times and reported the sixth refusal. Sign remained at zero with all five sends available. Paid activation preserved usage and a further publication incremented it to six. Share's full tests also exercise concurrent senders and SQLite connections, retry, rollback, deletion, the UTC boundary and qualified restoration. |
| Sign usage | Go race tests passed for native and legacy sends through the real handler with a synthetic provider. They cover the sixth refusal, preserved uncertain sends, duplicate retries, Paid usage, expiry, missing accounting, UTC rollover, restart and qualified restoration. The combined process run used Sign's private management API and verified receipt rejection, activation and restart. It did not drive the Sign desktop send workflow in that same deployment. |
| Linux native Admin | The live view used actual service data. Wide light (1200 by 850) and compact dark (390 by 760, 150% text) were captured with matching AT-SPI trees. Keyboard activation focused the masked receipt field, scrolled it into view and restored focus to its entry action after cancellation. The AT-SPI client emitted event-signature warnings, but tree and focus queries worked. |
| Other platform gates | Windows, macOS and a human screen reader were not run. The Docker-based Share deployment rehearsal was syntax-checked, not executed. |

Ran scoped Rust formatting, tests and strict Clippy for Admin, Auth client,
Auth server and Share server. The full Go race suite and vet ran for the Sign
candidate. To repeat the combined service and headless proof, build the local
binaries and viewer and run `scripts/test-plan-usage.py --help`. The probe owns
its temporary listeners, TLS root, credentials, mail spool and stores. The
native screenshots and paired trees are in
`/tmp/linchpin-249-live-native.zPXK9P/` on the rehearsal machine.

The Auth owner candidate #258 and the Sign #79 owner candidate still need
integration against the target branch. Share's owner schema migration is
included in the local stack. Private listener composition for owner-managed
Share operations remains an integration dependency. Older unprovisioned Share
installs retain the pre-onboarding behavior until Operations binds and
provisions plan state. Later-reconciled Sign acceptance accounting stays with
#79. A complete older snapshot cannot prove that no later usage occurred.
