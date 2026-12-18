# Firm setup cutover/recovery core (partial)

This isolated Rust transition protocol accepts references to a previously verified,
approved and prepared release and a previously verified installed identity from a
future caller. It requires a verified backup and durable intent acknowledgement
before runtime mutation, and externally checked bounded health before success.
Failure leads to rollback, with a separate previous-release health check; failed
rollback or health requires manual recovery. An outstanding intent observed on
restart is interrupted and must not be replayed automatically.

The protocol is not connected to the application or a real runtime. A future
driver must enforce exclusive operation, evidence verification, bounded checks,
and durable intent lifecycle (including safe terminal recording and clearing).
Backup format and adapter, operational durable storage, Docker/runtime integration,
and Windows qualification are outside this slice. Synthetic tests do not establish
installed readiness, backup validity, durability, or actual recovery.
