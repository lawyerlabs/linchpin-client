# Synthetic service-state cutover rehearsal

This opt-in Linux rehearsal exercises the **fixture-only** firm-setup cutover
driver against synthetic Auth and Share processes. It is not an installer,
production backup, custody service, or authorization to deploy. The fixture
uses a private stopped-writer snapshot and a separately held synthetic age
identity. The operator must independently trust the local Docker daemon and
socket, all supplied executables and paths, the remote helper, and the SSH host
key. A Unix socket alone does not establish Docker locality. Do not run this
against real firm data or a daemon whose endpoint may change during the run.

The launcher uses an owner-only runtime parent, creates a fresh evidence root,
pins the selected local Docker socket and daemon identity, and runs each phase
in a disposable `--network none` container. A host-side, single-fixture Unix
socket relay sends only the retained archive and two fixed corruptions to the
approved key host over strict host-key-verified SSH. It pins the fixture peer and
archive hash, rejects other requests, and distinguishes rejected ciphertext from
transport and helper failures. The remote helper never returns the identity.
Successful decryption sends the plaintext archive back over SSH to the fixture.
Its first request also checks a different synthetic remote identity and a
missing identity. The relay assumes an exclusively controlled local account
and directory; it is not a general decryption authorization boundary.

The driver first verifies the retained archive in scratch. It starts Auth and a
Share candidate with an invalid public URL, checks Auth remains live and Share
fails with the expected configuration diagnostic, and invokes the driver's
rollback. The fixture restores the same archive into a fresh directory, checks
its inventory and identity, starts Auth and Share, signs in the synthetic user,
and retrieves matching attachment bytes using the pre-existing synthetic link.
Another phase deliberately exits the container's PID 1 after apply. A new
container verifies the journal references that exact retained archive, observes
an interrupted state, and confirms that a retry invokes no effects.

The fixture deliberately retains its owner-only synthetic working roots,
including plaintext databases, synthetic credentials, and logs, in addition to
the encrypted archives and journal. It prints their location even on later
failure. Review their contents and ownership before any cleanup. The launcher
does not recursively delete them. It stops only a container whose exact ID,
daemon identity and invocation label it can verify; uncertain teardown is an
error and leaves state for inspection. A killed launcher or host failure can
leave containers, remote helpers or plaintext in an uncertain state.

## Running

Build the Auth server, Share server, Share CLI, and feature-enabled firm-setup
test binary from the intended source revision in a dedicated Cargo target.
Build the synthetic age helper from the existing backup module:

```sh
cd deploy/firm/backup
GOPROXY=off go build -o /absolute/private/path/service-state-age ./rehearsal/service_state_age
cd ../../..
```

Provision two **new synthetic** age identities on an approved separate host:
one recovery identity and one wrong-key test identity. Keep both there with
owner-only permissions, retain the public recipient locally, and verify the
remote helper and SSH host key independently. Do not print or transfer either
private identity. Then run the launcher with absolute, trusted paths:

```sh
python3 deploy/firm/rehearsal/run_service_state.py \
  --docker-socket /absolute/path/to/local-docker.sock \
  --runtime-parent /absolute/owner-only/synthetic-directory \
  --bin-dir /absolute/path/to/synthetic-binaries \
  --test-binary /absolute/path/to/firm-setup-test-binary \
  --age-binary /absolute/path/to/service-state-age \
  --recipient /absolute/path/to/public-recipient \
  --ssh-identity /absolute/path/to/approved-ssh-identity \
  --known-hosts /absolute/path/to/verified-known-hosts \
  --target '<user>@<verified-host>' \
  --remote-helper /absolute/path/to/remote/service-state-age \
  --remote-identity /absolute/path/to/remote/recovery-identity \
  --remote-wrong-identity /absolute/path/to/remote/wrong-identity
```

The launcher currently expects Ubuntu 26.04-compatible host binaries and
Python 3.14, using the pinned Ubuntu base in its source. It mounts those inputs
read-only and makes no registry pulls. The explicit test binary is produced by
`cargo test -p linchpin-firm-setup --features compose-rehearsal --lib --no-run`.
An ordinary test run with the opt-in environment absent does not run this
rehearsal. The launcher captures the actual pass and interruption outcomes.

This exercise does not verify a real previous release image or candidate image,
an installed Windows operator path, automatic recovery after interruption,
independent administrative control of the custody host, or power-loss
durability. The production backup format and encryption library remain open
under ADR 0015. Keep #360, #341 and #345 open until their remaining gates are
met.
