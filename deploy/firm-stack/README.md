# Firm stack topology preview (#342)

This is an **inspection-only Compose draft**, not a release or install artifact. It has disabled entrypoints, no published host ports and no real image references. Run `python3 deploy/firm-stack/test_preview.py` from the checkout to render it with generated fake digests. The tests use `docker compose config` only; they do not pull images, create networks, start services, or verify signed releases.

## Offline service rehearsal

On a Linux Docker host with cached Rust dependencies and the exact Ubuntu base
identified in the script, run `python3 deploy/firm-stack/rehearse_offline.py`.
It builds Auth, Linchpin browser application and Share from the checkout, packages them into
uniquely tagged local images, and runs them via `compose.rehearsal.yaml` in an
isolated loopback-only namespace. Use a non-root host account. No host ports,
registry publication, live credentials or external services are involved.

The script checks local Auth login, Linchpin browser application health and signed-out response,
and the Share recipient listener's asset and route boundaries. It restores
stopped synthetic Share state into a scratch copy. It then replaces Linchpin browser application
with deliberately invalid configuration, observes the failed startup, restores
the previous configuration and probes all three services again.

This is not the release stack. The viewer assets are route fixtures, Auth mail
is a stub, and the Linchpin browser application Auth URL is deliberately not connected. The
rehearsal does **not** test staff sign-in through the edge, real Tailscale
Serve/Funnel, the hosted Signing relay, encrypted all-service backup, or
rollback across image versions. The example app config's HTTP Auth URL
cannot be used unchanged: the running binary requires HTTPS. Production
wiring needs a trusted TLS path or an explicitly reviewed loopback contract.

## Signed offline boot proof (#326)

The signed offline boot proof (`rehearse_signed.py`) verifies the offline
signature-to-image-to-container chain with the production licensing authority
verifier. The licensing authority is not part of this repository, so the proof
lives in the checkout that carries the authority, alongside the
`compose.signed-rehearsal.yaml` and `compose.candidate-rehearsal.yaml`
overrides. This repository keeps the [offline service
rehearsal](#offline-service-rehearsal) above.

## ADR decisions carried into the draft

- [ADR 0015 §§1–4](../../docs/adr/linchpin/0015-firm-container-stack.md): Linchpin browser application, Auth and Share share the staff Tailscale sidecar's network namespace so private listeners can remain on loopback. A second Tailscale node owns the public recipient hostname and has its own state and egress. The two edge containers share only the internal Share recipient transit network. Hosted Signing and Documenso are not installed on the firm PC. Linchpin browser application uses the outbound firm relay after Auth admission; the relay does not call into the firm.
- [ADRs 0012–0014](../../docs/adr/linchpin/INDEX.md): Staff HTTPS mounts only the approved Auth routes and `/app/`; never mount the whole Auth router at `/` as a catch-all. Keep admission, management and product-private routes off both edges. The public edge forwards only the Share recipient allowlist (`/s/{id}`, `/v1/shares/*`, `/assets/*`), not an unrestricted prefix or the staff origin. Auth, not either proxy, owns the staff session.
- [ADR 0015 §§5–7](../../docs/adr/linchpin/0015-firm-container-stack.md) and [ADR 0016](../../docs/adr/linchpin/0016-annual-licensing.md): The firm controls local state and the backup key. The draft does not mount credentials, export Auth/Share state to the recipient node, or define backup commands. Auth mail and Sign use the outbound Linchpin API. Share keeps its local receipt. Each image in a release must be pinned in a verified release manifest; applying it requires firm-admin approval.

## For the deployable artifact

| Item | Required wiring, not implemented by the preview |
| --- | --- |
| Image roles | The normal Setup build accepts release schemas 3 and 4. Schema 3 requires exactly these roles in order: `app`, `auth`, `share`, `init`, `backup`, `tailscale`. Schema 4 adds `plugins`, then `draft`. Only the synthetic Windows pilot build accepts schema 2. Both edges use the same verified Tailscale digest with separate settings and volumes. Schema 1 is retired and rejected by Setup. See the [role decision](../../docs/plans/firm-stack-release-role-gap.md). |
| Staff listeners | Use loopback within the staff namespace: Linchpin browser application `127.0.0.1:7000`, Auth `127.0.0.1:8080`, Share staff `127.0.0.1:8095` from the existing app configuration. Keep Share management and private Auth admission loopback-only; no host ports, general reverse proxy or public access. |
| Public Share | Choose a dedicated non-overlapping Docker transit subnet. Bind the recipient listener to its specific transit IP (never `0.0.0.0`). Trust only the recipient sidecar's specific transit IP. Qualify both Serve and Funnel allowlists with synthetic traffic; the Compose network alone does not enforce route filtering or listener binds. |
| Local paths | On Windows 11 Pro/Enterprise with Docker Desktop/WSL 2 Linux containers, use a firm-admin-selected existing local data root for generated configuration and protected credential files. Mount only each service's own config and required credentials read-only; do not pass secret values through Compose variables. Persist Auth, Share, Linchpin browser application and each Tailscale node separately. The future backup service needs scoped read access and a separate firm-selected write destination. The setup tool must check capacity and access, not rely on a default home directory. |
| Health and isolation | Linchpin browser application already has loopback `GET /health`. For Auth, a loopback sign-in page is a liveness signal, not proof of admission or mail readiness. Share has no dedicated health endpoint in this baseline; qualify its private sender path and the public path with a synthetic fixture, without creating anything in a live firm. For #344, propose short per-request timeouts (e.g. 2 seconds) under a single bounded startup deadline (e.g. 30 seconds, to be validated on Windows). Fail closed if required probes cannot run. Distinguish an unavailable external relay from a broken local bind. |

Signatures cover `linchpin-release-v<schema>\x00` followed by the exact manifest bytes. Each role's reference must use the contract path `ghcr.io/lawyerlabs/linchpin/<role>@sha256:<64 lowercase hex>`; this rule does not establish that an image exists or is available. The authority serves one configured envelope, not both schemas concurrently. Do not select a schema for the live feed until the setup verifier and deployable stack artifact can consume it.

The real artifact still needs an available Tailscale image at its contract path, shipped image entrypoints and volume permissions, route configuration, and a decision on backup packaging. Do not replace the disabled entrypoints with guessed commands or add fallback mutable images. A future #343 consumer must supply references from its signature-verified input, not arbitrary environment values; #344 owns apply, health checks and rollback. #345 is still the real Windows setup/recovery gate.
