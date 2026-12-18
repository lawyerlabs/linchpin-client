# Admin authorized read inventory

Inventory for #178 at `ad7153c41`. Service owners retain authority over their
data. The presence of a route or client is not evidence that a firm installation
has been configured or is authorized to disclose a result.

| Read | Current service operation | Admin integration and evidence | Remaining service work |
| --- | --- | --- | --- |
| Sign plan and usage | Sign handles `GET /manage/v1/plan` with private Auth admission in `services/signing/plan_management.go`. | `apps/admin/src/plan_connection.rs` delegates for Sign and performs the service read. The [merged mixed-deployment rehearsal](2026-12-14-plan-usage-merged-acceptance.md) exercises authorized, denied, wrong-audience, revoked and unavailable cases. | Later uncertain-send reconciliation belongs to #79. |
| Share plan and usage | Share owns `GET /manage/v1/plan` on its private management listener with Auth admission in `services/share/src/plan_management.rs`. | Admin delegates for Share and independently shows its result. The merged rehearsal exercises denied and unavailable reads without treating them as zero. | #250 tracks additional combined recovery evidence. |
| Staff account and membership | Auth owns browser session and staff management. `apps/admin/src/ui.rs` opens the configured private Auth management page. | Auth's browser enforces its own session and staff permissions. | A dedicated Admin membership read needs a service contract and owner decision. |
| AI activity, providers, and models | AI provides `/v1/admin/ai/activity`, `/v1/admin/ai/providers`, and `/v1/admin/ai/models` through an injected `AIReadAuthority` in `services/ai-workflows/adminui/shared_reads.go`. | Admin contains typed read clients. Its regular launch keeps these unavailable without a configured shared authority. | Production Auth-to-AI authority, firm binding and deployment remain in #189; synthetic test authority is not a production permission contract. |
| Share readiness, senders and devices | The [Share administration contract](../../linchpin/contracts/firm-apps/workflows/share-admin-proposed.md) specifies private readiness, sender and device reads. | The regular Admin launch does not connect these routes. Synthetic checks are labelled. | Share owner #256 is implementing the private admission routes. Admin #257 consumes the confirmed service contract. |
| Backup and restore | The [operations proposal](../../linchpin/contracts/firm-apps/workflows/share-admin-proposed.md) separates successful backup and verified restore observations. | Admin reports backup readiness as unverified. | Operations and Share must provide authoritative, installation-bound observations before Admin can claim either outcome. |
| Email delivery and signing setup | No authorized configuration status read was found in the current service operations. | Admin reports these setup tasks as unavailable or unverified. | Owning services must define the read, permissions and validation semantics. |

Tailscale or another private-network boundary cannot identify the staff member.
The Sign management test additionally verifies that an admission response for
another firm cannot disclose usage and that the read recovers when the binding
is corrected. Share's admission validator also rejects a wrong-firm decision.
These are synthetic boundary tests, not end-to-end wrong-firm tests for both
products.
New reads must bind the Auth installation and current actor, enforce operation
permissions at the owning service, and discard stale results after session,
firm, origin or installation changes. Verify allow, deny, wrong firm, revocation,
offline and recovery for each read as it is wired. Do not log tokens, receipt
contents, recipient links, documents or customer information.
