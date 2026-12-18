# Shared workspace technical and token audit

## Scope and method

Impeccable 4.1.3 native audit adapted to this native Rust/egui desktop project. The skill's mobile-specific HIG/Material checks are inapplicable: no iOS/Android, touch-device or mobile distribution claims follow from the root `adaptive` designation.

Source baseline: fetched `origin/linchpin-apps-dev` at `be64975e459fb96023596b5bfd2334053d7b5950`, containing PR #192 (`897db340b`). Documentation work is based on `origin/dev` at `f01177f252ea1f0e5245a63ed7932fc48699697d`; that branch does not yet contain the shared crate. Source citations below refer to the audited integration SHA, not files available on the documentation branch.

Inspected shared shell/theme production Rust and JSON assets, Sign production UI/theme/entry point and Admin production UI/entry point/model. Read existing theme, pane/focus and scroll regression tests and verification records. Used a literal/API scan followed by manual classification. Tests, examples and synthetic fixture dimensions are excluded from production-token findings. This is not a repository-wide audit of Word, PDF, Share or every Craft dependency.

Historical visual evidence inspected with paired accessibility records:

- Sign: `<scratch>/linchpin-theme-correction/native-polish-final-v2/host/light-1/native-run/host-tools.{png,json}` and navigation tree; earlier full-request capture/tree under `native-fulltask-final/host/light-1/native-run/`.
- Admin: `/tmp/linchpin-admin-preview-kqM1py/light.{png,txt}` and `dark-enlarged.{png,txt}`. The enlarged 520x820 capture exposes named controls and larger text in the platform tree.

These captures have no asserted exact-SHA provenance to the latest integration commit and do not prove fresh behavior. Source, existing regression coverage and historical visual evidence are reported separately. No browser detector applies to native Rust.

## Native conformance and health

The inspected implementation uses native eframe windows, Craft controls and platform appearance/text-scale input. No webview shell is present in scope. Full platform conformance remains **unqualified** without fresh Windows/macOS and end-user screen-reader proof.

| Dimension | Assessment | Evidence / limit |
| --- | --- | --- |
| Accessibility | Mechanisms and regression coverage present | Named controls, real focus helpers, hidden-body behavior and announcements; no fresh screen-reader, traversal or contrast run. |
| Performance | Not scored | No startup, frame-time, memory or long-list profiling. Admin fixture completion is synchronous state mutation, not a live network integration. |
| Appearance and theming | Strong token foundation; geometry exceptions | Theme resolves semantic light/dark colours, type, motion, scale and host-widget styling; see token inventory. |
| Platform conformance | Native foundation; qualification open | Desktop scope differs from the skill's mobile checklist. |
| Adaptivity | Existing fallback covered; new requirements missing | Text-aware fit decisions and focus/scroll regression coverage exist; resizing and durable layout preferences do not. |

No numeric total is assigned: unmeasured dimensions must not be represented as tested quality. No P0/P1 defect is established within this bounded assessment; that is not release clearance. Findings: four P2 items (three new-design gaps, one existing translation-path bypass), plus the geometry inventory below.

## Prioritized findings

### A1 — P2: supporting panes cannot be resized

- Location: `crates/linchpin-workspace/src/lib.rs:58-67,109`.
- Category: Adaptivity. Panels use `.resizable(false).exact_size(width)` and type-scaled fixed widths.
- Impact: users cannot rebalance document space and supporting content as agreed in the new design.
- Recommendation: add bounded pane resizing through fitting native/Craft APIs with a keyboard alternative. Keep fit calculations and rendering on the same measured widths.
- Classification: confirmed gap against the newly agreed brief, not a regression against the previous fixed-layout contract.
- Suggested workflow: `/impeccable adapt`, then `/impeccable harden`.

### A2 — P2: presentation choices reset on a new session

- Location: `apps/sign/src/ui.rs:160-188`; `apps/sign/src/main.rs`; `apps/admin/src/ui.rs:70-115`; `apps/admin/src/main.rs`.
- Category: Adaptivity. Sign defaults both panes open; Admin constructs fresh booleans/view indices. No layout preference load/save path appears in the inspected shell/adapters/entry points.
- Impact: remembered app/task-type arrangements requested by the owner are absent.
- Recommendation: persist validated presentation preferences separately from document/draft state, using existing settings mechanisms where they fit. Define restore, reset, invalid-data and failed-write behavior before implementing.
- Classification: new-design gap. In-session stable pane scopes are already implemented and are not equivalent to restart persistence.
- Suggested workflow: `/impeccable harden`.

### A3 — P2: Sign reserves application navigation for unavailable destinations

- Location: `apps/sign/src/ui.rs:922-974,1074-1080`.
- Category: Conformance to the newly selected composition. Start rail is always allocated; Docs/PDF entries are disabled and the Applications view repeats unavailable destinations.
- Impact: occupies horizontal space and adds a navigation level before actual integrated app switching is supported.
- Recommendation: defer the application rail in the next scoped refinement while retaining necessary task navigation and access to all supported tools. Do not confuse it with useful pane-collapse rails.
- Classification: new-design gap; unavailable destinations are labelled honestly in the current implementation.
- Suggested workflow: `/impeccable distill`.

### A4 — P2: Sign tooltip bypasses the translation resolver

- Location: `apps/sign/src/ui.rs:601,608`.
- Category: Accessibility/localization. `on_hover_text("Choose a local PDF file")` and disabled Send hover text are passed directly to egui rather than resolved through the product translation path. The disabled explanation is an English constant, not a resolved translation at this call site.
- Impact: future translated UI can retain English tooltip/recovery explanation despite translated controls. This is a source-path finding, not a claim about a tested non-English build.
- Recommendation: resolve English keys through the established translator and ensure essential disabled-action explanation is available without pointer hover. Audit equivalent host-widget text paths when touching this area.
- Suggested workflow: `/impeccable clarify`, `/impeccable harden`.

## Hardcoded-token assessment

Verdict: **colour and typography consumption are largely token-driven; layout geometry has a small, meaningful set of embedded design decisions.** No production raw colour values or literal font sizes were found by the scoped Rust scan and manual review. The JSON theme and size files are intentional definitions, not violations.

| Location at audited SHA | Embedded value / behavior | Classification and impact | Recommended treatment |
| --- | --- | --- | --- |
| `crates/linchpin-workspace/src/lib.rs:62-63` | `288 * body / 16`, `320 * body / 16` | P2 geometry configuration outside size tokens. Scales with type, but pane-width theme changes cannot govern these values. | Give default widths a single named owner, consume matching existing size roles where semantics fit, then layer user widths above defaults. Do not duplicate type scaling already applied by resolved sizes. |
| `crates/linchpin-workspace/src/lib.rs:67` | `body * 24` primary minimum | Named shell policy, not a colour/type violation. It is fixed across task content. | Retain one explicit shell-owned default; validate actual task requirements. Tokenize only if a real shared size role fits. |
| `apps/sign/src/theme.rs:32,39-40` | baseline `16`, document bar `67`, header `56` | P2 geometry drift risk. Shared `size.panel_header` already exists; separate Sign metrics encode related anatomy. Not all fields are necessarily live production consumers. | Trace usages before removing or consolidating. Distinguish document-title header from pane/app header rather than assuming identical size. |
| `apps/sign/src/ui.rs:713,716` | padding multipliers `0.6`, `1.2` | P2 appearance tuning through fractional token math; the second factor corresponds to twice the first. Coupled adjustments make header tuning less obvious. | Use an explicit compact header-padding role or one locally named derived inset if that is the real invariant. Avoid creating a token for every multiplier. |
| `crates/linchpin-theme/assets/linchpin-sizes.json` | `size.dock.column: 320`, pane header `56`, body `16`, gaps and radii | Legitimate design-token definitions. The dock-column token is not consumed by `Shell::of`'s end-width calculation. | Check semantic fit and scaling at the pinned Craft revision before reuse; same number does not prove same responsibility. |
| `apps/admin/src/ui.rs:259` | zero corner radius on heading focus rectangle | Small fixed appearance choice, no demonstrated defect. | Preserve unless focus anatomy is intentionally changed; do not create a speculative token just for zero. |
| Shared `strip` | two entries and width divided by two | Cardinality/layout arithmetic for the actual two-choice API, not design-token debt. | Change only if real consumer membership requires a different cardinality. |
| Theme adapter | `1000`, `0`, `1`, `u8::MAX`, RGBA channels | Unit conversion, identity/default, clamp and type conversion, not visual choices. | Keep ordinary arithmetic local. |
| Sign footer reservation | button token plus twice padding, zero minimum scroll height | Layout relationship, including a documented short-height fix. | Preserve invariant; do not replace with another unexplained fixed height. |

Theme positives: `LinchpinTheme::root_env` uses system mode/contrast, text scale and motion; `apply_egui` maps surfaces, ink, borders, radii, spacing and fonts from resolved tokens. Admin's explicit heading size reads the title token. Shell rails, headers, dividers, focus strokes and body spacing use tokens. Tests in `apps/sign/tests/it/theme.rs` cover contrast pairs, shape/type relationships and motion preference behavior, but were only read in this audit, not rerun.

A fresh arithmetic check of 32 explicitly declared palette pairs passed: normal/muted text and control-edge/focus colours against panel, raised, sunken and canvas surfaces in light/dark. Minimum text ratios were 5.89:1 light and 8.67:1 dark; minimum control/focus ratios were 3.62:1 light and 4.62:1 dark. This checks the JSON colour declarations, not the Craft-resolved high-contrast palette, disabled/selected states, every rendered pairing or actual pixels.

## Systemic observations and next actions

The principal drift risk is overlapping ownership of shell geometry and app header metrics, rather than a proliferation of app-level hex colours. Pane movement preserves in-session widget identity; persistence must not be inserted into that rendering helper as document ownership. Fixed width configuration and lack of resize are related but separate concerns.

1. `/impeccable shape`: confirm the [refinement brief](workspace-design-brief.md), particularly constrained-space behavior and preference recovery.
2. `/impeccable extract`: consolidate only demonstrated shared geometry roles, preserving Craft ownership and avoiding a parallel token system.
3. `/impeccable adapt` and `/impeccable harden`: implement resizing, validated preferences and reachable recovery in a separately scoped change.
4. `/impeccable distill` and `/impeccable clarify`: remove unsupported-app navigation overhead and fix translation-path bypasses.
5. `/impeccable audit`: rerun on the resulting implementation with focused checks and fresh native evidence.
6. `/impeccable polish`: final bounded visual pass.

The owner may select these individually or together; implementation is not bundled into this audit. No new screenshots, benchmarks, Cargo tests, builds or Clippy runs were performed. Documentation verification is reported separately. A full numeric health score remains withheld until its dimensions have proportionate evidence.
