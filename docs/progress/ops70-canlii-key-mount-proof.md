# Ops #70 — CanLII key mount proof (local, synthetic only)

Fake keys only, no live CanLII, no image pull or publish, no deploy/push/merge.

## Ran in containers

`canlii_container_reads_service_written_key` (ignored test, run with `-- --ignored`)
drives the real management routes (set, replace, delete) through
`Service::open_with_mount` and the shipped `linchpin-canlii:local` image with
`--pull=never --network none --read-only --cap-drop ALL --security-opt
no-new-privileges`, separate read-only key and token bind mounts, and
`--user <uid>:<gid>` of the test process. Absent key gives `setup_required`;
a set key gives `unavailable` (key read, upstream unreachable); the SHA-256 of
the file seen inside the container changes on replace and equals the host
digest; delete returns `setup_required` on the same running container. A
second container with the image default user 10001 gets `setup_required`
while a key is set, recording the rule that the container user ID must equal
the owner of the key file (the default user cannot read it when the service
runs with a different user ID); a peer container
without the key mount has no key file; `docker logs` of every container
contain no fake key. Containers are removed by a Drop guard, also on panic.

## Ran in the test harness (not containers)

Joined Rust test `joined_management_api_projection_canlii_reader_and_expiry`:
management API, projected mount, real `CanliiService::with_secret_file`, and a
fake upstream. Rotation and deletion are visible on the next call; expiry
stops dispatch and set/replace, the key stays `configured`, and admin delete
still works. No key appears in any collected response body or in the SQLite
file. Further harness tests cover forced audit failure, retry after a failed
uninstall or mounted-copy deletion, and the module gate on enable.

## Not proven

The plugin service itself has not run in a container. No container reached an
upstream (all runs use `--network none`). Keys are protected by file
permissions (owner-only), not encrypted at rest.
