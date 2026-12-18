# Share publication allowance

The #248 service slice records successful publication in the same SQLite
transaction that makes a share ready. Authenticated sender devices share a
deployment's independent five-creation UTC-month allowance. Repeated commits
reuse the durable publication. Deleting a share does not delete its usage
record. Current paid Share grants remove the cap while continuing to count.

For an isolated new installation, provision the operator-selected UUID
with `share-server admin --db FILE plan provision DEPLOYMENT_ID`. The
same public-key configuration file is supplied to `share-server serve
--plan-config FILE` and `share-server admin --db FILE plan usage FILE`.
It is a JSON object containing a canonical `deployment_id` and a `keys`
object from issuer key IDs to unpadded base64url Ed25519 verification keys.
An empty key set is usable for Free only. Operator commands rely on existing
server-local OS custody. An eligible deployment is never initialized
automatically, and provision refuses databases with publication history.

A configured service refuses new publications when plan state is missing or
invalid. Existing recipient access and completed idempotent responses remain
independent. Removing the authority configuration from a provisioned database
blocks new publications. Historical unprovisioned fixtures retain their
existing mode until explicitly onboarded. An existing deployment with
unqualified history needs an accounting migration before onboarding.

The in-process HTTP tests cover concurrent connections, different senders,
failed publication rollback, retry, deletion, restart, UTC rollover,
paid expiry and a local status read. Auth-backed Admin reads/activation and
cross-component acceptance remain open. The Docker rehearsal, live deployment
and hosted platforms were not run.
