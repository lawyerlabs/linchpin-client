# Offline acceptance scenarios: one Sign workflow, three entry points

Proposed tests, not evidence of passing behavior. Use two distinct synthetic PDF snapshots A and B, two document identities, fictional recipients, and one in-memory recording signing service. Record operation names, opaque references and digests, not bodies or personal data. Run the same interaction sequence against each dock adapter; use a simulated receiving host for Print.

| Given / action | Observable result |
|---|---|
| Open Sign from Docs or PDF, then cancel before creating a draft | One panel for the correct document; no service calls. Keyboard focus enters the panel and returns to the opener; verify accessible names and focus in the accessibility tree. |
| Print normally; separately choose Open in Sign on a print job with a restricted page range | Ordinary print records no Sign calls. Explicit handoff opens review on the generated output, not the source PDF; still no service calls until confirmation. |
| Review A, confirm create, assign signer two a field on page two, save and reopen | One create with bytes equal to A; reopen reproduces recipient/placement from the fake service; no send. Document contents contain no package data. |
| Switch documents while a request for A is in flight; return its result while viewing B | B acquires neither A's draft nor its confirmation. Closing the originating instance does not redirect its result. |
| Replace A with B after review, or change package details after final confirmation | Old confirmation cannot dispatch send. A changed PDF requires new review; changed recipients/fields require a new package summary and confirmation. |
| Disable the package before dispatch; reopen its toolbar shortcut | No new service calls. Merely possessing a reference is not a grant. |
| Explicitly confirm an unchanged reviewed package; fake service accepts | Exactly one send for the expected reference and digests. Display acceptance, not email delivery. |
| Fake an ambiguous send; resume the blocked reference from another host | Show uncertainty with no retry or clear control; no second send. No host can clear the service's block. |

Out of scope: proving PDF rendering fidelity, an OS printer integration, post-build package installation, provider behavior or mail delivery. A fake pass cannot qualify any of those.
