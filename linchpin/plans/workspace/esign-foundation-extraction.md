# Standalone Sign foundation: reuse from PDF #105

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../../../docs/adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

## Branch and preservation boundary

The owner requested `feat/esign-foundation` based on current `origin/dev`, not on the full PDF feature stack. Initial base: `b2178426bee40f001eddc78aa01c0042bf313338` (ADR 0008 merged). The #105 worktree/branch is not reset, rebased, edited, committed or claimed by this extraction. The separate main checkout's uncommitted PDF changes are also untouched.

The approved user journey remains [the Sign baseline](linchpin-sign-user-journey-design.md). Standalone local PDF preparation is first-release scope (#118/#117); Docs handoff follows in #129. This branch is a task branch for a focused foundation slice, not permission to maintain a permanently divergent release branch.

## What #105 actually contains

At inspection, `feat/105-integration` had six commits beyond its common history with `origin/dev`, plus an uncommitted UI/automation layer. “All source changes are uncommitted” was therefore inaccurate.

| Commit | Existing scope | Reuse disposition |
| --- | --- | --- |
| `0ad6add20` | Displayed page-frame geometry tests/model helpers | PDF-specific. Preserve; evaluate with the standalone renderer, not as provider-coordinate proof. |
| `581a801b7` | Validated service-package response view | Extract host-neutral service validation first. |
| `46025693c` | PDF UI snapshot capture | Keep the PDF adapter; reuse validated-save/snapshot policy deliberately, not its UI dependencies. |
| `de83b479b` | Service wire mapper, loopback example and root workflow adjustment | Mixed ownership. Split pure service protocol from PDF placement and example before reuse. |
| `a92abd5ed` | Reject array-shaped service replies | Preserve in the extracted validator through `object_shaped`; no relaxation of fail-closed behavior. |
| `252992463` | Literal-loopback transport and shared PDF flow runner | Keep local-adapter semantics. Do not treat as a hosted transport implementation or adopt its preparation sequencing. |

The uncommitted layer includes automation dispatch/tools, validated save snapshots, PDF menus/commands/canvas, remote dialogs, and local-sign/control-path placement cleanup. Those are not copied into the standalone branch. Another UI verification process was active during inspection; its exit/result is not available through this agent's harness, so the historical handoff's last UI gate is not marked passed here.

## Confirmed sequencing incompatibility

In #105, `flow::Step::Create` dispatches the workflow's create action. The wire mapper builds `POST /v1/drafts` with the PDF as the request body. The existing Go `createDraft` handler then invokes `provider.createDraft`.

Therefore Create is **not local preparation**. The old create → place → save → review → send sequence cannot become standalone Sign's preparation sequence. Remote package save also dispatches a service PUT; it is not a local autosave implementation.

For standalone Sign, keep PDF selection, recipients, placements and draft persistence on the device before explicit Send. If the legacy provider draft/package operations are reused, they can run only inside the post-confirmation submission path. Their partial failures need durable submission identity and recovery without duplicate draft creation or distribution; do not assume the old send-block tests cover that entire new boundary.

## First extraction

`crates/sign-workflow/src/service_package.rs` imports the existing, unchanged validator and its five existing tests from #105's `apps/pdf/crates/engine/src/remote_sign/service.rs`. Apart from module documentation, its source is identical. It exposes the existing reference/PDF binding, bounded reply parsing, fail-closed `send_block`, geometry/schema checks and package digest extraction without depending on a PDF engine or GUI.

This is the **Linchpin service's application-specific response contract**, so it lives with the existing application-owned Sign workflow crate. Generic JSON parsing remains in serde/serde_json; this is not an app copy of a reusable general-purpose parser that belongs in Craft. The root crate adds workspace serde/serde_json dependencies at already locked versions, not a dependency on the PDF app. The remaining unmerged PDF branch still has its validator; its adapter can switch to the shared owner in a coordinated follow-up, rather than editing another active worktree.

Limits deliberately preserved:

- This is the legacy server-backed package reply schema, not the local preparation model or the complete new standalone field contract. Name fields and new protocol versions need separate qualified changes.
- A parsed package or digest is metadata, not authenticated consent or permission to dispatch.
- Missing/invalid block state fails closed, but the module does not persist state or perform recovery itself.
- No network transport, remote Create/Save operation, token-file reader, PDF geometry implementation, editor UI or existing offline workflow behavior is changed by this extraction.

## Verification

Before import, ran the original source's five tests in an isolated offline harness, seeded from the existing PDF lockfile so cached yanked dependency versions were retained. All five passed. The first unseeded offline resolution failed on the cached/yanked serde version; no package upgrade or network fetch was used to work around it.

After import, in the actual new root workspace:

- `cargo fmt -p linchpin-sign-workflow --check` and `cargo fmt --all --check`: passed.
- `cargo test --offline --locked -j 2 -p linchpin-sign-workflow`: five preserved validator tests and five existing workflow integration tests passed; none ignored or removed.
- `cargo clippy --offline --locked -j 2 -p linchpin-sign-workflow --all-targets -- -D warnings`: passed. Existing workspace-manifest/unused-patch warnings were emitted separately; none were suppressed.
- `cargo xtask layers`: passed, 21 crates with no layering violations.
- `cargo check --offline --locked -j 2 -p linchpin-sign-workflow --target wasm32-unknown-unknown`: passed for the changed crate (not the full WASM application).
- Validator code and tests compared byte-for-byte with the #105 source after module documentation: identical.
- `git diff --check`: passed.

No full application/desktop, platform accessibility, provider, mail, repository, whole-workspace test or full WASM application qualification is claimed. The #105 UI/control fix's final background result is not known here. No live credentials, uploads or invitations were used.

## Next slices

1. Review the response-validator ownership extraction independently; keep behavior changes out of that review.
2. Define/test the standalone **local** draft and review model for multiple parallel recipients and field-first assignment. Bind exact PDF bytes, recipients, fields and destination to confirmation. Do not call legacy Create/Save during preparation.
3. Split reusable service wire types/validation from `pdfcraft_render::PageInfo` placement mapping; coordinate the PDF adapter's shared-code adoption without changing its in-progress UI work.
4. Specify the hosted submission and retry/recovery boundary (#119/#108), including draft creation after confirmation. Qualify the transport rather than widening the loopback allowlist without a reviewed authorization/deployment design.
5. Build the approved standalone workspace over those commands; preserve the automation and accessibility requirements. Complete #105's PDF editor surface separately, not as a release prerequisite.

No step here resolves hosted allowance scope, exact retention timing or #126 deployment-conformance evidence, and no task/acceptance issue is closed by this extraction.
