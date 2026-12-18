# Admin first-delivery baseline

Reviewed on `linchpin-apps-dev` at `4dc101106` (#231). This record covers
#171–#175 of #170. The [Admin README](../../apps/admin/README.md) documents
the locked native launch and headless fixture commands.

## #171 · Ownership and availability

| Owner | Existing operation and evidence | Minimum private read still needed |
| --- | --- | --- |
| Auth | ADR 0012 specifies staff sign-in and private APIs. The combined branch has no Auth service that supplies Admin's staff identity. | Auth derives an active firm member and revocable session for the service audience. Treat missing sign-in, refused credentials, disabled membership and unavailable authority as distinct where the service can substantiate them. |
| Sign | The native app prepares requests. The adapter owns signing drafts and provider operations. The non-mutating loopback check in the [signing handoff](../operations/signing-prototype-install-handoff.md) proves routing and unauthorized rejection. | A Sign-owned read returns the adapter's service identity, observation time and substantiated readiness. A routing response alone proves no provider readiness, and Admin receives no draft or provider data. |
| Share | Sender endpoints authenticate Share devices. Server-local administration owns sender and device management. The [runbook](../operations/share.md) records the isolated deployment and recovery procedure. | A Share-owned private read returns installation, deployed bundle, observed time and substantiated storage readiness. The [management proposal](../../linchpin/contracts/firm-apps/workflows/share-admin-proposed.md) defines the review boundary. Recipient routes and sender credentials have no Admin authority. |
| Operations | The Share rehearsal proves restoration on its isolated test installation. Admin has no firm backup evidence producer. | Separate observations for a successful backup and a verified restore. Bind each to the installation, recipient origin and deployed bundle. Missing, stale or mismatched evidence stays unverified. See the [recovery evidence proposal](../../linchpin/contracts/firm-apps/workflows/share-recovery-evidence.md). |

For each real read, the product service authorizes the active staff member
for the current firm and operation. The response contains only the service
identity, safe status and timestamp and any explicitly approved evidence
reference. Admin distinguishes offline transport, refused sign-in, denied
permission, missing capability, empty results and service failure. On refresh,
sign-out or firm change, discard old evidence and results from superseded
requests. Do not infer readiness from transport, installation from readiness,
or recovery from a backup. The [consumer contract](../../apps/admin/service-availability.md)
and #178 track the live integration.

Admin and Sign use `linchpin-theme` and `linchpin-workspace`. The separate
theme extraction and shared-shell work are already on the target branch.
The workspace manifest pins Craft to `21804e1e7e523b7d17d6ad6b80d401eee3e14320`;
Admin has no Sign app dependency. The consolidated Rust gate is
`.github/workflows/apps.yml` (#232). The separate AI workflows gate also
exercises the native AI TLS probe.

## #172–#175 · Evidence and disposition

| Issue | Baseline evidence | Remaining |
| --- | --- | --- |
| #172 | Standalone shared theme extraction `486e682d2` and shell reuse #192. Both apps use the shared crates and pinned Craft controls. [Responsive adoption](../../linchpin/docs/ui-foundation/responsive-native-adoption.md) records Sign light and dark comparisons with paired accessibility trees and scoped regressions. | Further native acceptance is #176. |
| #173 | The locked native entry point launches without staff identity and leaves protected capabilities unavailable. The responsive Admin tests cover actual focus, retained task results, and the keyboard route back from compact navigation. #217 records the native responsive captures and trees. | Platform and human screen-reader qualification are #176. |
| #174 | #231 exercises all six checklist links, checks heading focus, and confirms that a successful synthetic retry leaves every checklist row unverified. The Add signing test returns to the existing destination with its partial result retained. The loopback AI probe tests session replacement, dropping an obsolete pending result and sign-out. | Real firm completion evidence and its invalidation require the authorized integrations. No completion is advertised in this baseline. |
| #175 | Native and headless availability use the same refresh/retry state. The explicit fixture distinguishes loading, empty, denied, failed and recovered states. The default is unavailable. The native result uses a live region and leaves backups unverified. The availability fixture has no asynchronous service result or network operation. | Production identity errors and superseded availability requests belong to the live reader in #178. Existing cancellation coverage is for the synthetic AI TLS probe, not a live availability client. |

This baseline does not qualify protected writes, live email, operational
backups or a production sign-in flow. Native visual acceptance, human
screen-reader use and separate Windows and macOS evidence remain in #176.

## Exact-base Linux checks

```sh
cargo fmt --all --check
cargo test --locked --offline -p linchpin-admin -p linchpin-workspace -- --test-threads=1
cargo clippy --locked --offline -p linchpin-admin -p linchpin-workspace --all-targets -- -D warnings
cargo build --locked --offline -p linchpin-admin -p linchpin-sign
```

All passed. The suite ran 14 Admin and five shared-workspace integration
tests. The headless availability command yielded unavailable (exit 1),
empty (0), denied (1), failure (1) and recovery with explicit retry (0).
No new screenshots were taken for this documentation-only baseline.
