# Synthetic init experiments — not an installer

## Offline layout preflight

The `main.rs` standalone prototype is not an image, production provisioning procedure,
readiness check or authorization to deploy. It does not create or inspect an
identity, database, configuration, credential, certificate, sidecar or account.
It always returns the typed `NotReady` outcome (CLI exit 3); errors return exit 2.
No output contains input paths or secrets. There is no network operation.

Build with `rustc --edition 2024 deploy/firm/init/main.rs -o <output>` and test
with `rustc --edition 2024 --test deploy/firm/init/tests.rs -o <test-output>`
then run the test output. Run only against an existing, empty, disposable,
synthetic absolute directory: `<output> --synthetic-root <directory>`. Never
point it at firm data. The caller must exclusively control the root and every
ancestor for the whole run; checks and file operations are not atomic against
concurrent renames or mount changes. Host junctions, ownership, filesystem
identity, permissions across service UIDs, capacity and Windows/Docker mount
semantics are not qualified. Do not use this as a security boundary.

The fixed draft mount suffixes `auth`, `share`, `linchpin-web`, `tailscale-staff`,
`tailscale-recipient` follow the inert deployment proposal. `share/blobs` is a
synthetic choice for Share's required `--blobs` directory, not a published
contract. Each is created if absent and checked by exclusive creation and
removal of a temporary empty file. Existing files and identities are never
intentionally replaced. An interruption can leave a probe; probes are never
reused or removed by a later run. A same-process probe collision fails closed.
A writable probe only establishes that this process could create a file at that
moment, not that a service can access it, or that writes are durable.

## Still required, separately

- **Administrator inputs and configuration:** collect and validate real admin
  email/name and deployment-specific origins, RP ID and addresses. Auth uses
  the JSON shape and validation in `services/auth/src/config.rs`; Share uses
  the CLI flags in `ee/services/share/src/config.rs` (`--db`, `--blobs`,
  `--listen`, `--public-url`, `--viewer-dir`). This prototype neither generates
  nor validates configuration, including synthetic configuration. No example
  placeholders are suitable production inputs.
- **Identity:** `auth-server bootstrap --data-dir DIR --admin-email EMAIL
  --admin-name NAME` and `auth-server installation init --data-dir DIR` are
  distinct one-time operations. Existing Auth commands refuse repeated creation;
  this prototype cannot prove their postconditions after interruption and will
  not run them. Share opens its own SQLite database and blobs through its store;
  this prototype does not create or migrate either. Never replace an identity
  to recover from an ambiguous partial run.
- **Enrolment and credential:** authority enrolment and secure credential storage,
  and Auth admission credentials, require separate authorized steps. No secret
  is accepted, read, generated or printed here.
- **TLS:** certificates, keys, private ingress and routing need separate
  configuration and qualification; `reverse_proxy` is not evidence of TLS.
- **Sidecars and recovery:** Tailscale state, network isolation, verified backup
  and restore, and end-to-end readiness are separately required. Directories
  alone do not configure any of these.

## Controlled synthetic Auth role

`role.py` separately exercises exactly the Auth bootstrap and installation-init
commands for a disposable synthetic fixture. It is **not** a complete firm
installation or production installer. It generates only the fixed synthetic admin
inputs; it does not create or validate Auth, Share or linchpin-web service
configuration. In particular, its SQLite fixture assertions are not Auth's
configuration validator, nor a stable Auth identity inspection API. Configuration,
TLS, Share initialization, enrolment and readiness remain unimplemented.

Run with Python 3 on Unix, with an absolute path to a trusted Auth binary built
from this checkout and an existing empty owner-only directory. Every ancestor
must be owned by root or the current user and not group/world writable, as Auth
requires. The directory and all ancestors must remain exclusively controlled;
the checks are not race-free and do not qualify mounts or service UIDs. Never
use real state or an untrusted binary.

```sh
python3 deploy/firm/init/role.py --synthetic-root /absolute/private/scratch \
  --auth-server /absolute/path/to/auth-server
PYTHONDONTWRITEBYTECODE=1 python3 deploy/firm/init/test_role.py
```

The persistent marker and fixed directory contents prevent adopting unrelated
state. A retry uses a read-only SQLite fixture check to distinguish an empty,
bootstrapped, or installed state and refuses ambiguity, mismatches, sidecars,
unsafe permissions, a malformed key length, or command failure. Key length
does not prove that the key is the original or can authenticate existing data.
The marker and its directory are synced before Auth writes; this does not
qualify full initialization durability after power loss. It never replaces an identity. A failure
inside Auth can leave an ambiguous partial store that requires investigation in
a new disposable fixture, not automated recovery. SQLite schema changes can
break the fixture assertion. No credentials are issued or printed.

Direct execution **does not enforce network isolation**. Only the two fixed Auth
commands are invoked, and they do not open a listener in the inspected source;
for an isolation rehearsal run the command inside an independently prepared
container with `docker run --network none`, a trusted Auth binary and the
private scratch directory mounted at absolute paths. This prototype neither
builds nor installs images. A successful exit means only that those synthetic
Auth fixture assertions passed, not that a firm is ready.

See `deploy/firm/README.md`, ADR 0015, and the draft firm-stack-v2 contract.
