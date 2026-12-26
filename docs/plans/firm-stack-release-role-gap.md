# #342: Firm stack release role decision

**Note (2026-12-26):** Schema 2 is history. The verifier now accepts schemas 3 and 4
(`apps/firm-setup/src/release.rs`). Schema 4 adds the `plugins` and `draft` roles.

The operator-approved schema 2 resolves the role mismatch between the signed release contract and the ADR 0015 firm-local topology. The [Compose topology preview](../../deploy/firm-stack/README.md) remains inspection-only, non-runnable, and is not a release or installation artifact.

| Component | Firm-local schema 2 role |
| --- | --- |
| Linchpin browser application, Auth, Share | `app`, `auth`, `share` |
| Init and backup | `init`, `backup` |
| Staff and recipient Tailscale sidecars | `tailscale`: both use the same verified digest with separate node identities and state |
| Hosted Signing and Documenso | None; these are not firm-local images |

Schema 2 requires exactly one image per role, in this order: `app`, `auth`, `share`, `init`, `backup`, `tailscale`. Its Ed25519 signing input is `linchpin-release-v2\x00` followed by the exact manifest bytes. References must match `ghcr.io/lawyerlabs/linchpin/<role>@sha256:<64 lowercase hex>` for their role. These registry paths are contract requirements, not evidence that images have been built, published, or are available.

Schema 1 is retired: Setup rejects it, including its former `staff-web` role, and it is not a firm-stack installation plan. The authority serves one configured pre-signed envelope, not parallel schema feeds. Do not select schema 2 for the live feed until both the setup verifier and the deployable stack artifact can consume it. Do not work around the contract with independently pinned sidecars, invented entrypoints, or a hosted signing container installed at the firm.

## Remaining work

1. Define the versioned deployable Compose artifact and use only the fixed verified role-to-digest mapping as image inputs. Establish available images, entrypoints, privileges and backup packaging. Keep the staff namespace, separate public recipient node, no published host ports, and existing ADR 0015 hardening. Document non-secret local paths and bounded health probes; keep credentials outside the artifact.
2. Use synthetic manifests and Compose rendering to show that all roles map, shared uses take the same digest, and missing, extra, swapped, mutable or wrong-registry references fail before deployment. Check the rendered service roles, mounts and network isolation. Do not pull images or start the stack as part of this slice.
3. Pass the artifact to #343 for verified release preparation and #344 for backup, apply and rollback. Actual Windows install/recovery remains #345. No production or pilot deployment follows from this contract work alone.
