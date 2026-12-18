# #360: synthetic configuration failure and retained restore

Using the isolated binaries and base image in the retained service experiment,
the synthetic runner stopped its Auth and Share processes, retained their
encrypted snapshot, and tried Auth with an unavailable private TLS CA. Auth
exited with its `cannot read private TLS CA` preflight error. The fixture's
source entry types, modes and file hashes matched its pre-attempt inventory.
The runner then restored the retained archive to a fresh directory, compared the
fixture inventory, adapted Auth's absolute paths, and verified a fresh synthetic
Auth login and retrieval of the existing Share attachment. A separate process
subsequently authenticated that archive and compared its entries to the stopped
source. The retained archive SHA-256 was
`f4c5844bde110cb158c5164b4aa757b5192e9d37571c0e911e8b0489e05a846f`.

Terra Pi reviewed an earlier version and found the failure reason was not
checked; the rerun required the CA preflight diagnostic. This is a synthetic
configuration rejection followed by a manual restore, not a running candidate's
readiness failure or an installer-driven update and rollback. It used one
container with bind-mounted binaries and one host; the key and archive were
not in independently protected custody. It does not qualify image-version
rollback, interruption recovery, or production backup durability.
