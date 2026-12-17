# Firm stack topology preview (#342)

This is an **inspection-only Compose draft**, not a release or install artifact. It has disabled entrypoints, no published host ports and no real image references. Run `python3 deploy/firm-stack/test_preview.py` from the checkout to render it with generated fake digests. The tests use `docker compose config` only; they do not pull images, create networks, start services, or verify signed releases.

## Offline service rehearsal

On a Linux Docker host with cached Rust dependencies and the exact Ubuntu base
identified in the script, run `python3 deploy/firm-stack/rehearse_offline.py`.
It builds Auth, Linchpin Web and Share from the checkout, packages them into
uniquely tagged local images, and runs them via `compose.rehearsal.yaml` in an
isolated loopback-only namespace. Use a non-root host account. No host ports,
registry publication, live credentials or external services are involved.

The script checks local Auth login, Linchpin Web health and signed-out response,
and the Share recipient listener's asset and route boundaries. It restores
stopped synthetic Share state into a scratch copy. It then replaces Linchpin Web
with deliberately invalid configuration, observes the failed startup, restores
the previous configuration and probes all three services again.

This is not the release stack. The viewer assets are route fixtures, Auth mail
is a stub, and the Linchpin Web Auth URL is deliberately not connected. The
rehearsal does **not** test staff sign-in through the edge, real Tailscale
Serve/Funnel, the hosted Signing relay, encrypted all-service backup, or
rollback across image versions. The example linchpin-web config's HTTP Auth URL
cannot be used unchanged: the running binary requires HTTPS. Production
wiring needs a trusted TLS path or an explicitly reviewed loopback contract.

## Signed offline boot proof (#326)

Run `python3 deploy/firm-stack/rehearse_signed.py` on a Linux Docker host with
Compose, BuildKit, cached Rust/Go dependencies and the pinned Ubuntu base already
available locally. Put a **local Go 1.26.10 or newer** toolchain on `PATH`; the test
does not download a compiler. It builds fresh local Auth, Linchpin Web and Share
images and three fixture role images. A test-only authority generates an ephemeral
Ed25519 key, signs their actual manifest digests in a v2 envelope, verifies it with
the production authority verifier and hands off only the verified role list.

The rehearsal maps the verified GHCR role references to their exact digest under
unique `localhost/` repositories. Docker must already resolve each local
repository-and-digest reference. It validates the rendered Compose inputs before
startup, forbids pulls or builds at startup, and compares each running
container's engine image ID to the locally resolved digest. The test rejects an
altered signature payload and a *validly signed* release with a digest that does
not match the local role. Both offline namespace holders consume the same signed
fixture digest. After the bad-configuration replacement, the same image identity
checks are repeated.

The test boots five containers: the three real product binaries and two **offline
namespace stand-ins**, not Tailscale. The signed init and backup fixture images
are not started and do not establish readiness. This is a proof of the offline
signature-to-image-to-container chain, **not** a real GHCR pull, a tested installer
engine adapter, an all-role boot, private Auth TLS/Serve/Funnel qualification, or
a release. It publishes no ports or images and uses no operator data or keys.

### Candidate role images (optional)

To exercise the real candidate role code, pass `--candidate-role-images EDGE
INIT BACKUP`, replacing each name with a trusted, already-loaded
`localhost/<repository>@sha256:<manifest digest>` reference. Use only disposable
images built from the reviewed candidate sources:

- **Edge:** the candidate edge Dockerfile with the upstream `tailscaled` binary
  and recipient relay. Both containers start userspace `tailscaled`, with
  independent fresh tmpfs state and no network or login. The recipient also
  starts its relay, but has no reachable upstream in this rehearsal.
- **Init:** the candidate Rust layout preflight as entrypoint, with
  `--synthetic-root /scratch`. Its expected exit is `3` (`NotReady`), not a
  successful initialization.
- **Backup:** the candidate Go backup test binary (`go test -c`) as entrypoint,
  with a private tmpfs and its compiled-in fixtures. Its expected exit is `0`
  for those tests only. It is not a production backup command.

The same signed v2 chain checks the image of all seven containers, and the
rehearsal checks the edge processes and both helper exits. There is no fallback
to stand-ins when this option is supplied. Auth, Linchpin Web and Share can boot in
this synthetic run despite the init result; **a real installer must not apply
a release with that result**. Candidate packaging inputs are separate from the
merged source; this option neither builds nor endorses those images.

## ADR decisions carried into the draft

- [ADR 0015 §§1–4](../../docs/adr/linchpin-dev/0015-firm-container-stack.md): Linchpin Web, Auth and Share share the staff Tailscale sidecar's network namespace so private listeners can remain on loopback. A second Tailscale node owns the public recipient hostname and has its own state and egress. The two edge containers share only the internal Share recipient transit network. Hosted Signing and Documenso are not installed on the firm PC. Linchpin Web uses the outbound firm relay after Auth admission; the relay does not call into the firm.
- [ADRs 0012–0014](../../docs/adr/linchpin-dev/INDEX.md): Staff HTTPS mounts only the approved Auth routes and `/app/`; never mount the whole Auth router at `/` as a catch-all. Keep admission, management and product-private routes off both edges. The public edge forwards only the Share recipient allowlist (`/s/{id}`, `/v1/shares/*`, `/assets/*`), not an unrestricted prefix or the staff origin. Auth, not either proxy, owns the staff session.
- [ADR 0015 §§5–7](../../docs/adr/linchpin-dev/0015-firm-container-stack.md) and [ADR 0016](../../docs/adr/linchpin-dev/0016-annual-licensing.md): The firm controls local state and the backup key. The draft does not mount credentials, export Auth/Share state to the recipient node, or define backup commands. Auth mail and Sign use the outbound firm service. Share keeps its local receipt. Each image in a release must be pinned in a verified release manifest; applying it requires firm-admin approval.

## For the deployable artifact

| Item | Required wiring, not implemented by the preview |
| --- | --- |
| Image roles | Approved schema 2 requires exactly these roles in order: `linchpin-web`, `auth`, `share`, `init`, `backup`, `tailscale`. Both edges use the same verified Tailscale digest with separate settings and volumes. Schema 1 remains valid but is not a firm-stack installation plan. See the [role decision](../../docs/plans/firm-stack-release-role-gap.md). |
| Staff listeners | Use loopback within the staff namespace: Linchpin Web `127.0.0.1:7000`, Auth `127.0.0.1:8080`, Share staff `127.0.0.1:8095` from the existing linchpin-web configuration. Keep Share management and private Auth admission loopback-only; no host ports, general reverse proxy or public access. |
| Public Share | Choose a dedicated non-overlapping Docker transit subnet. Bind the recipient listener to its specific transit IP (never `0.0.0.0`). Trust only the recipient sidecar's specific transit IP. Qualify both Serve and Funnel allowlists with synthetic traffic; the Compose network alone does not enforce route filtering or listener binds. |
| Local paths | On Windows 11 Pro/Enterprise with Docker Desktop/WSL 2 Linux containers, use a firm-admin-selected existing local data root for generated configuration and protected credential files. Mount only each service's own config and required credentials read-only; do not pass secret values through Compose variables. Persist Auth, Share, Linchpin Web and each Tailscale node separately. The future backup service needs scoped read access and a separate firm-selected write destination. The setup tool must check capacity and access, not rely on a default home directory. |
| Health and isolation | Linchpin Web already has loopback `GET /health`. For Auth, a loopback sign-in page is a liveness signal, not proof of admission or mail readiness. Share has no dedicated health endpoint in this baseline; qualify its private sender path and the public path with a synthetic fixture, without creating anything in a live firm. For #344, propose short per-request timeouts (e.g. 2 seconds) under a single bounded startup deadline (e.g. 30 seconds, to be validated on Windows). Fail closed if required probes cannot run. Distinguish an unavailable external relay from a broken local bind. |

Schema 2 signatures cover `linchpin-release-v2\x00` followed by the exact manifest bytes. Each role's reference must use the contract path `ghcr.io/lawyerlabs/linchpin/<role>@sha256:<64 lowercase hex>`; this rule does not establish that an image exists or is available. The authority serves one configured envelope, not both schemas concurrently. Do not select schema 2 for the live feed until the setup verifier and deployable stack artifact can consume it.

The real artifact still needs an available Tailscale image at its contract path, shipped image entrypoints and volume permissions, route configuration, and a decision on backup packaging. Do not replace the disabled entrypoints with guessed commands or add fallback mutable images. A future #343 consumer must supply references from its signature-verified input, not arbitrary environment values; #344 owns apply, health checks and rollback. #345 is still the real Windows setup/recovery gate.
