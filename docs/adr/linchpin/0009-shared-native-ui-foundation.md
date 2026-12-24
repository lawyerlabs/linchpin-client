# ADR 0009: Reuse Craft for the Linchpin native UI foundation

**Status:** Proposed repository record of the owner-agreed direction. The owner agreed to build on Craft rather than maintain a fork. Whether a separate compiled Linchpin UI library is needed remains unresolved; this ADR does not approve its creation or a dependency migration. Requires PR review before merge.

**Date:** 2026-12-13

**Amended (2026-12-24):** [ADR 0028](0028-browser-only-staff-app.md) removes the native staff apps. This record now
applies only to the Firm Setup window.

## Context

Sign, PDF and Docs should share a coherent native UI without rebuilding the existing Craft design system. [storytold/craft-libs](https://github.com/storytold/craft-libs) already supplies shell/runtime infrastructure, theme and appearance machinery, widgets, panels/rails, canvas primitives and platform/quit infrastructure. A Linchpin brand does not itself require a fork or a wrapper around each upstream API.

The [shared workspace standard](../../../linchpin/plans/workspace/shared-workspace-standard.md) is already owner-approved. It explicitly preserves host-native chrome, document windows and product-specific behavior, and directs reusable generic widgets to Craft. This ADR records implementation direction, not a replacement standard or approval to redesign every app.

## Direction agreed with the owner

1. Build the Linchpin native UI foundation using compatible, immutable pins of canonical Craft libraries. Do not start by copying or renaming the toolkit.
2. Reuse Craft's existing design elements. Linchpin owns brand configuration and product-specific compositions only where existing configuration and components do not already cover them.
3. Preserve app ownership of domain state: Sign recipients, review and local drafts; PDF edits, document sessions and undo; Docs editing, layout and persistence. Shared close presentation must not silently standardize save or recovery semantics.
4. Adopt incrementally. Carry proven PDF shell/control lessons into Sign without requiring a complete PDF editor first. Do not make shared UI adoption a prerequisite for the independent draft-safety work in #133.
5. Keep generic reusable improvements in Craft where appropriate. Any upstream contribution or publication needs its own authorization; this ADR authorizes none.

## Unresolved issue: does Linchpin need its own compiled UI library?

The goal is shared design and behavior, not a predetermined crate. Evaluate these options against actual consumers:

| Option | Benefit | Cost / gate |
| --- | --- | --- |
| Direct Craft consumption plus common design guidance and theme configuration | Least indirection; reuses existing toolkit directly | Check whether app implementations would duplicate substantive Linchpin behavior. |
| Small Linchpin UI library above Craft | One implementation of genuinely shared Linchpin theme/compositions | Must demonstrate a shared responsibility in two consumers, compatible dependencies and a boundary that preserves app semantics. Do not mirror every Craft crate or invent a general app framework. |
| Maintained Craft fork | Independent control over underlying APIs and fixes | Own patch maintenance, upgrade reconciliation and compatibility testing. Not selected; reconsider only for a demonstrated material need that composition or a feasible upstream change cannot satisfy. |

**Decision gate:** prove one real Sign slice and exercise the same candidate composition/theme in a second consumer, preferably the existing PDF proof. Compare duplication and consumer-specific exceptions. Then record whether direct consumption suffices or identify the exact minimal shared library surface. A second experimental consumer is evidence, not production qualification or a forced Docs migration.

## Candidate capabilities and boundaries

| Craft capability | Initial use / constraint |
| --- | --- |
| `craft-ui-shell` | Native runtime and suitable shell/controls; preserve existing host chrome rather than adding a redundant shell. |
| `craft-theme` | Linchpin theme configuration through existing tokens, respecting platform appearance, scale and contrast. |
| `craft-ui-widgets` | Existing controls for app-specific forms, lists, review and dialogs; prefer fitting reexports to unnecessary direct dependencies. |
| `craft-ui-panels` | Required sections and collapse/expand rails; arbitrary docking is not a prerequisite. |
| `craft-ui-canvas` | Separate evaluation when real page rendering/placement is in scope; not proof of PDF geometry, accessible document content or editing support. |
| `craft-platform` / `craft-quit` | Existing platform and lifecycle infrastructure; apps retain save, discard, recovery and failure policy. |

## Evidence and compatibility gap

The local PDF investigation reports a built/launched native consumer, 17 backend checks and seven native checks. Native Add comment timed out; native comment/save/close, recovery and full document accessibility remain incomplete. Synthetic backend preview timings do not establish complete UI performance or lower combined memory.

Inspected source references (branch-specific, not promises about future dev):

- PDF experiment: `.worktrees/pdf-ui-boundary/investigations/pdf-ui-boundary/REPORT.md`, `craft-libs-review.md`, and `native/Cargo.toml`; branch `investigate/pdf-ui-boundary`. The `investigations/` directory was untracked when this ADR was drafted; preserve it and arrange a separately reviewed durable evidence record before relying on it after cleanup.
- Sign: `apps/sign/Cargo.toml` and workspace `Cargo.toml` on `fix/sign-118-local-preparation`, PR #134.
- PDF consumer uses Craft `9888a585552d872ec94734daf064f96a0a25c41e`, patched egui `f5025284445ea19c35f746d96fc0b75468b3f560`, and `glow`.
- Sign workspace's inspected `craft-ui-test-kit` uses Craft `21804e1e7e523b7d17d6ad6b80d401eee3e14320`; patched egui uses `c4550042e06a4bb43b2c453464b21e247e295dff`. Sign enables `wgpu`.

These pins differ. Do not copy the PDF manifest into Sign or assume a facade resolves type/version incompatibility. Inspect all relevant workspace dependencies and build the actual consumers. Any required pin move remains a separately reviewed change, with affected workspace checks. Verify APIs and licenses at the selected revision rather than inferring support from latest-main documentation.

## Approved design references in dev

All paths below are repository-relative; HTML is an offline synthetic design artifact, not application code or native acceptance evidence.

- [Prototype index and provenance](../../../linchpin/plans/prototypes/README.md).
- [Approved Sign workspace v2](../../../linchpin/plans/prototypes/archive/linchpin-sign-workspace-v2.html).
- [Sign journey and product boundaries](../../../linchpin/plans/workspace/linchpin-sign-user-journey-design.md).
- [DraftXSpace review/action reference](../../../linchpin/plans/prototypes/archive/draftxspace-review-and-export.html).
- [DraftXSpace field/control reference](../../../linchpin/plans/prototypes/archive/draftxspace-balanced-package.html).
- [Accounting panel/rail reference](../../../linchpin/plans/prototypes/archive/accounting-ai-panel.html), not authorization for AI functionality.

## Work required to settle and implement the decision

Tasks below are proposed work, not completed checks or newly created GitHub issues.

| Order | Bounded task | Deliverable and acceptance | Dependency |
| --- | --- | --- | --- |
| 1 | Establish compatibility | Inventory actual pins, reexports and required APIs in Sign and PDF; choose compatible consumption strategy; demonstrate consumer compilation. Identify any isolated pin-change PR needed. | Inspect current shared worktrees and ownership first. |
| 2 | Map approved design to existing components | Map theme, shell, recipient controls and required panel/rail interactions to pinned Craft APIs. List concrete gaps; no speculative wrappers or canvas promises. | Task 1 API inventory; can overlap compatibility build. |
| 3 | Implement one Sign adoption slice | Open local document, edit recipient, expose autosave/error state and preserve close/reopen behavior using fitting Craft controls/tokens. Verify keyboard and AccessKit behavior. | Compatible pins and Sign implementation available; coordinate #133/#136 UI edits. |
| 4 | Exercise real second consumer | Use candidate theme/composition in PDF proof without changing imported PDFCraft or document ownership. Identify actual duplicated behavior and necessary exceptions. | Candidate surface from task 3; must not inherit unverified comment/save claims. |
| 5 | Resolve library packaging | Amend this ADR with evidence-backed choice: direct consumption or exact minimal Linchpin shared crate scope, consumers and ownership. | Tasks 3–4. |
| 6 | Extend only required workspace behavior | Deliver remaining scoped panel/rail interactions with focus restoration, retained state and truthful unsupported states. Keep dependency changes and domain behavior changes separately reviewable. | Task 5; follow approved per-app adaptation. |

Task 1 can proceed independently of implementing #133. Shared `apps/sign/src/ui.rs` changes require explicit file ownership/sequencing. Do not reset or overwrite another worker's changes in shared trees. Check current PR/issue status before starting; this document does not claim live CI or merge state.

Verification for changed Sign code: `cargo fmt --all --check`, `cargo test -p linchpin-sign`, `cargo clippy -p linchpin-sign --all-targets -- -D warnings`, `cargo xtask layers`, `cargo xtask wasm`, and `git diff --check`; add asset checks if assets change and affected-workspace checks for pin changes. Native evidence must pair screenshots with accessibility-tree inspection and exercise keyboard focus, hidden-panel behavior, errors and lifecycle safeguards. Report unrun/blocked checks honestly.

## Safety and non-goals

- Sign remains local-only before explicit future Send. No provider request, upload, invitation or credential use follows from UI adoption.
- Preserve exact fallback text until rendering is genuinely supported: `Preview metadata only — PDF rendering is not available in this build`.
- Preserve #133 ownership, explicit recovery and failed-save safeguards. Shared controls do not prove these behaviors.
- No full editor replacement, mandatory cross-app migration, generic recovery engine, new AI scope or multi-document signing scope.
- No dependency on another application's Rust crates. No production HTML/webview implementation.
- No merge, release, upstream publication or deployment is authorized by this ADR. ADR changes require a PR targeting `dev`.

## Consequences and reconsideration

We can reuse established design components now while avoiding premature framework ownership. Direct consumption may remain sufficient; a Linchpin library is justified by substantive shared code, not its name. Compatibility work and app-level accessibility/lifecycle evidence remain necessary either way. Revisit the no-fork direction only with a concrete blocker, alternatives, maintenance owner, patch scope and update strategy for explicit review.


## Implementation checkpoint (2026-12-13)

The native implementation consumes Craft directly; it adds no `linchpin-ui` crate and changes no workspace Craft pin. The [compatibility inventory](../../../linchpin/docs/ui-foundation/compatibility.md), [two-consumer assessment](../../../linchpin/docs/ui-foundation/pdf-consumer.md), [theme port](../../../linchpin/docs/ui-foundation/theme-port.md) and [native Sign review](../../../linchpin/docs/ui-foundation/native-sign-review.md) record the bounded evidence and its limits. A shared Linchpin crate remains unjustified until two current consumers demonstrate substantive common presentation policy.

The owner subsequently selected the [unified workspace](../../../linchpin/plans/prototypes/archive/draftxspace-unified-workspace.html) for panel/rail layout, and the [full Sign task study](../../../linchpin/plans/prototypes/archive/linchpin-sign-full-task.html) for hosting Sign in that workspace. Sign v2 remains the journey/safety authority. [DESIGN.md](../../../DESIGN.md) records precedence. HTML remains design input, not shipped application code.

The [native implementation record](../../../linchpin/docs/ui-foundation/native-full-task-implementation.md) covers the retained task, contextual panes, narrow replacement, keyboard focus and save/recovery evidence. Sign's preparation model remains unchanged from #134; concurrent draft ownership remains separate. The experimental PDF frontend remains research, with its inherited qualification limits; this checkpoint does not assert production PDF accessibility, comment/save completion or rendering in Sign.

## Workspace visual authority follow-up

The owner subsequently approved the [combined Geist workspace](../../../linchpin/plans/prototypes/current/linchpin-workspace-geist.html) and explicitly directed archiving the earlier Sign studies. It now governs new shared workspace appearance and composition. The [archive](../../../linchpin/plans/prototypes/archive/README.md) preserves earlier snapshots and their original checksums. This follow-up changes neither Craft reuse nor app-owned domain/safety boundaries; it does not claim implementation or release acceptance.
