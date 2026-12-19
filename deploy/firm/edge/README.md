# Candidate firm edge image — not ready for deployment

This is an **unqualified, unprovisioned candidate**, not an installable or
ready edge. Both signed `tailscale` roles are intended to use this same image.
It does not authenticate a node, install Serve or Funnel routes, turn on any
public operation, or supply onboarding. The image contains no Tailscale CLI.
The daemon starts in documented [userspace networking mode](https://tailscale.com/kb/1112/userspace-networking)
(`--tun=userspace-networking`), without a TUN device. Tailscale's ordinary
userspace proxy semantics do not make arbitrary namespace traffic transparent;
the staff-side network and reachability still require independent design and
testing.

## Provenance and build boundary

The Linux **amd64 only** daemon is extracted from Tailscale Inc's official
`https://pkgs.tailscale.com/stable/tailscale_1.106.6_amd64.tgz`, SHA-256
`c5913f5e0ffe507759df6bdc318c6668b808dd798dd48ccdb085403c3b702eb7`
(the upstream `.sha256` endpoint supplied this value). BuildKit verifies the
archive; the final image takes only `tailscaled`, not the upstream CLI or
systemd files. `LICENSE-TAILSCALE` reproduces the version's BSD-3-Clause notice
from `https://github.com/tailscale/tailscale/blob/v1.106.6/LICENSE` and is
included in the image. Tailscale is a trademark of its owner. Verify upstream
provenance, redistribution rights, the daemon's transitive components and
all applicable third-party notices independently before redistribution; the
upstream top-level notice alone is not a complete SBOM or licence review.

The build uses the pinned official Go builder already proposed by the adjacent
firm Dockerfile and copies its system CA bundle into the otherwise scratch
runtime. This CA bundle, the builder, upstream daemon and their contents are
**not audited or release-approved** by this draft. Review their provenance,
trust roots, licences, vulnerability status and SBOM before use. The
first-party supervisor and existing recipient relay are built statically with
no downloaded Go modules. No runtime shell or package manager is included.
Do not put credentials, state, local documents or other private data in the
build context. Use a clean reviewed source snapshot, not a populated working
tree. No build credentials or secret arguments are needed.

With a BuildKit-enabled Docker client, the static Dockerfile check (it does
not prove a successful build, executable ABI, or runtime isolation) is:

```sh
docker build --check --platform linux/amd64 -f deploy/firm/edge/Dockerfile --target tailscale .
```

A real build, digest/signature, SBOM, notices, reproducibility and native
runtime verification remain separate authorization and qualification steps.
Offline startup configuration tests, without Docker or Tailscale, are:

```sh
cd deploy/firm/edge && GO111MODULE=off go test ./...
```

## Startup contract and deliberate limitations

Mount a non-secret UTF-8 file at `/etc/linchpin-edge/mode`, read-only. It must
be exactly one of the following (one trailing newline is permitted):

```text
staff
```

```text
recipient
http://10.2.0.4:8080
```

The second line is an example only: it must identify the dedicated
recipient-only Share listener using a private IPv4 address and explicit port,
not the combined Share router. The supervisor starts the fixed first-party
relay only in recipient mode, at `127.0.0.1:8080`, forwarding to that origin.
The container must not publish this loopback port. Do not put credentials in
this file: the relay origin is passed as a non-secret process argument.

Each instance requires its **own** writable `/var/lib/tailscale` directory owned
by UID/GID 10001. On first use the supervisor writes a private role marker
(`.linchpin-role`) into it; on restart it requires that same marker, so a
restart reuses whatever Tailscale state that directory already holds. This
candidate cannot enrol a node itself; an identity must be established outside
it. A directory
that already belongs to the other role, or a non-empty directory with no
marker, fails closed before either child starts, so staff and recipient state
are never shared. Missing configuration or an invalid mode or origin also fail
closed. The supervisor starts no provisioning or routing commands; control
socket and state must not be exposed to other containers or users. There is
still **no supported onboarding, identity recovery, Serve, or Funnel workflow**
in this candidate, and no tailnet or hostname check: the image has no Tailscale
CLI, so pinning a restart to the expected tailnet and hostname is enforced on
the Windows staff device, not here. Do not work around this using a separate
CLI or credentials. Operator material and a separately reviewed implementation
are required before any such operation, including explicit safe shutdown,
authorization and state recovery. Neither configuration nor startup implies
readiness or permission to expose a recipient service.

The two modes do not establish network isolation, a recipient-only upstream,
TLS, health checks, ACLs, or a reviewed production topology. Restrict all
network paths independently and validate the boundary end-to-end before any
public exposure; see the firm-stack contract. Credentials must never be put in
image layers, environment variables, command arguments, or these examples.

## Windows staff pilot target

Build `--target windows-pilot` for the interactive staff-only pilot. Its
daemon and CLI come from the same checksum-pinned upstream archive. It
uses a separate named volume at `/var/lib/tailscale` and needs no published
host ports. The launcher must check that the container was created from the
approved image ID before starting the daemon. It must retain the same
container and volume across retries and expose the approval URL only in the
interactive launcher. The Windows pilot target does not implement the
recipient relay. Qualify volume ownership and identity persistence on WSLC
before relying on this target.
