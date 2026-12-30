# Free Share publication

[lawyerlabs/linchpin-ops#270](https://github.com/lawyerlabs/linchpin-ops/issues/270)
implements the [owner-confirmed offer](https://github.com/lawyerlabs/linchpin-ops/issues/269).
A provisioned Free Share deployment publishes files and notes without a monthly
cap. An expired Share receipt falls back to the same publication policy.
Explicit limits on current LM1 Share grants still apply.

Share still records successful publications in its existing SQLite transaction.
Retries do not count twice, a failed commit rolls back its count, and restored
ledgers retain their history. Size, request-rate and pending-upload checks and
recipient authorization, password and read-once protections still apply.

Upgrade Share first, then the staff app. Share retains the legacy numeric
allowance projection for older staff builds. Those builds may still display
the former allowance, while the service allows uncapped Free publication.
Current staff builds opt into the current usage shape for reads and activation.
This also supports rolling back the staff app while retaining the updated Share
service. Rolling back the service restores its old enforcement and may produce
an invalid legacy module row once usage exceeds that allowance. Keep the updated
Share service during a staff-only rollback. The signed-candidate rehearsal
must exercise both staff builds and an already-open browser tab.

The allowance does not bound retained ciphertext or the usage ledger. Qualify
storage growth at expected volume before rollout. Sent shows a bounded list and
reports omissions. Older links can remain usable even when their rows no longer
appear, and Sent cannot reach its delete confirmation for those omitted rows.
High-volume rollout requires qualification of retention and sender revocation.

The firm deployment grant in `ee/LICENSE` section 7 covers free features in the
unmodified official Share image identified in a signed Linchpin release.
Signed-candidate browser and installation qualification remain under
[lawyerlabs/linchpin-ops#275](https://github.com/lawyerlabs/linchpin-ops/issues/275).

The local Rust suites for Share server, Share client, Auth client, Share browser
module and staff app passed. The Share regressions cover more than five
publications, file and note publication, expiry, restore, retries, rollback
and a current capped LM1 grant. The existing public and sender tests cover
password lockout, read-once, request-rate, size and pending uploads. The updated
browser rehearsal is ready for the signed candidate.
