# Signed installer recovery guard

The signed manifest declares the guard policy. The installer checks the
rendered Compose layout before changes and uses each guarded release's
verified image pins for its own Compose operations. In-place updates require
matching topology. The installer checks the shared guard mount and startup
dependencies of the guarded services and archive jobs.

The rollback copy container holds the exclusive recovery lock. It persists an
incomplete marker tied to the saved release and data binding before deleting
live files, then clears it after comparing and syncing the restored files.
An interrupted restore can retry that copy. A marker owned by another restore
blocks rollback.

Qualification used synthetic data. Firm Setup passed 302 tests with one
existing ignore. The release manifest generator passed three tests. The
installer tests exercised a successful update and failed-update rollback
between two guarded releases using a Docker fixture. A separate real Compose
probe on an isolated Debian project verified lock and marker refusal at the
mark, delete, copy, verify, sync and clear fault points, followed by retry.
The probe used a synthetic service and did not exercise released firm images.

All five Go backup packages passed with the archive container's normal
`022` umask. The format 6 round-trip test separately created and restored an
encrypted archive, verified the recovered stack including Sign drafts, and
checked that Sign mail remained paused.
