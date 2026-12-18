# Share recipient HTTPS evidence for Admin

Issues #218 and #222 require a lawyer to verify that a recipient can open
and download a synthetic file. The [offline Admin fixture](../../apps/admin/README.md)
covers the native Share recipient client. The browser check below exercises
the recipient path independently.

At `5f27af7bf`, the Share CLI, server and WASM viewer were built from source
with locked dependencies. A temporary loopback TLS relay used a private CA
and an IP subject alternative name. The CLI trusted the temporary CA and
Chromium accepted the temporary leaf public key via an isolated SPKI pin.
The run adapted the [browser acceptance script](../../scripts/test-share-browser.py)
to place that relay in front of the service.

All three Chromium scenarios passed. The light and mobile-sized read-once
messages were consumed on completion, while the dark reusable message
remained ready. A wrong password left the read-once message available.
The downloaded file matched the source SHA-256, the fragment key stayed out
of public request URLs and bodies, and the sender received completion receipts.
Each capture was paired with its ARIA snapshot. The inspected trees exposed
the message heading, opened status and download link. Axe reported zero
violations for the requested WCAG 2/2.1 AA tags in all three scenarios.

The [Share deployment rehearsal](2026-12-14-share-stage7-operations.md)
records operator-side HTTPS and recovery checks. Admin-driven browser
verification, normal trust for a firm's public certificate, and evidence
bound to an authorized firm installation remain open. This run supplies
neither human screen-reader evidence nor physical-phone measurements.
