# Prototype port: stage 1 inventory

Authority: [DESIGN.md](../../../DESIGN.md), owner-confirmed [Unified layout](../../plans/prototypes/archive/draftxspace-unified-workspace.html), [Sign journey/reference](../../plans/prototypes/archive/linchpin-sign-workspace-v2.html), [workspace standard](../../plans/workspace/shared-workspace-standard.md). This corrects visual/composition gaps in the earlier integration proof. Scope is DESIGN stages 1–4, with separate commits and owner review afterward.

## Layout reference correction (2026-12-13)

The owner confirmed the Unified drafting workspace as the intended layout after inspecting the served references. Earlier stage 1 inventory and stage 2 theme data used Sign v2 alone; their successful control samples do not establish conformity with this layout. Keep the theme architecture and app safety boundaries. The subsequent [Unified phase 2 record](theme-port.md) now documents aligned theme values and native specimen evidence; actual app adoption and visual comparison are now recorded in [Sign composition](sign-composition-map.md).

| Concern | Selected Unified layout | Native mapping / remaining gate |
| --- | --- | --- |
| Start and End destinations | Matching icon-only tab strips, each with accessible names and tooltips; selected underline distinct from keyboard focus | Inspect pinned `craft_ui_shell::tabs::{TabStrip, Tab, TabKind, PanelTabLook}` for fitting strip behavior and `buttons::IconButton` for named compact actions. The pinned tab API lacks independent icon-only label suppression. The native specimen uses existing `choice::Segmented` icon entries with radio-group/checked semantics and verified native arrow/Home/End/Tab behavior; document this adaptation at adoption. |
| Context and pane anatomy | Contextual pane header, workspace/document identity, strip, selected body; document remains central | Keep real host chrome and supported destination membership. Sign maps Request setup to Start and field creation/assignment properties to End. Record its precise End-side grouping before coding; do not import drafting Assistant or Package. |
| Proportions | 18rem / flexible / 20rem at 16px root; 48px collapsed rails | 288/320px are comparison inputs, not mandatory native constants. Current `WorkspaceMetrics` now uses 288/320 values; native specimen captures exercise them. Sign adoption remains separate. |
| Density | 16/24 body; 56px pane header; 12px body padding; 44px tab targets | Phase 2 now implements 16/24 body, 56px pane headers and 12px insets, with 44-point native standard controls. Earlier Sign-derived values are historical inputs. |
| Colour and shape | Unified uses semantic OKLCH navy/neutral roles, restrained corners and visible focus | Current light pins follow the rendered Unified semantic roles; authored native dark/high-contrast adaptations and stronger meaningful control edges are documented in the phase 2 record. Real system preference and scaling evidence now accompanies the native samples. |
| Evidence | Pinned first-party artifact SHA `57232ac0cd83a481d41e9536629a95f5c89b6f3364ac897ea1585cba4a45db13` | Compare both expanded panels, selected destinations and collapsed rails at matched logical sizes. Pair each native screenshot with its finalized accessibility tree. A control gallery is theme evidence only. |

The selected artifact was rendered at 1440x1000 for inventory: `/mnt/sata/linchpin-theme-correction/reference-alignment/desktop.png`, paired `desktop.ax.json` and computed `layout.json`. The rendered panels measured 288/320 CSS pixels, both headers 56px, both body insets 12px, and all five icon-only tab targets 44px; their names and selected bodies were present in the browser accessibility tree. This is reference characterization, not native conformance evidence.

Native Sign stages 3–4 were outside the phase 2 correction and are now recorded in [the completion audit](correction-completion-audit.md). The table below preserves the original Sign-derived inputs for traceability; the current Unified values and native adaptations are documented in [theme-port.md](theme-port.md). The native workspace specimen now exercises the selected arrangement, without claiming actual Sign adoption.

## Pinned implementation surface

All APIs below were inspected at canonical Craft `21804e1e7e523b7d17d6ad6b80d401eee3e14320`, with the existing egui/winit pins. No dependency revision move is needed. `craft-theme`, `craft-ui-shell`, host/window and egui are already direct Sign dependencies.

| Prototype input | Craft/native mapping | Adaptation or gate |
| --- | --- | --- |
| White main surface; sidebar `#f8f9fa`; surround `#e9edf1` | `craft_theme::format::parse(bytes)?.theme`; semantic `surface.*` pins; `RootEnv::library_theme(Arc<ThemeDef>)` | Native application/window background stays distinct from the document/task surround. No fake paper canvas. |
| Navy `#1a3a5c`, ink `#0d1117`, secondary `#5d6673` | Theme seed plus explicit light-mode `accent.*`, `text.*` pins | Define a corresponding dark palette; do not force light values into system dark mode. |
| Control boundary `#8793a0`; decorative border `#c5cbd2` | `line.control_edge`, `line.border`, `line.divider` | Measure actual control/background contrast. Darken meaningful control boundaries where the reference misses 3:1; keep decorative rules quiet. |
| Focus `#0e5a96`, visible CSS 3px outline | Theme focus/overlay tokens and `AppSizes` stroke values supported by pinned size schema | Use native focus machinery and verify actual focus/ring, including dark/high contrast. No painted-only highlight. |
| Success/danger/warning colours | Theme status seeds/pins; existing Craft `Notice` and variants | Text and state labels remain explicit. Contrast checks use actual resolved pairs. |
| Rounded rectangles, button radius 6, input radius 4 | `AppSizes::parse` with `radius.button`, `radius.control`; optional theme `shape.button_radius` | Existing default capsules must be overridden intentionally. |
| 34px buttons/inputs, 6x11 padding | `size.control.md`, `size.button`, `space.pad.*` in `AppSizes` | Values are logical reference units; preserve platform/native scaling and keyboard target sizes. |
| Body 14/21, title 20, section 15, labels 12 | `typography.<role>.size/.line_height`, Craft type roles | Size overrides do not configure font weight/family. Use existing/native font stack and appropriate roles, no font asset import. |
| Primary / secondary / quiet / destructive hierarchy | Existing `Button::variant(Variant::PRIMARY/SECONDARY/GHOST/DANGER)` | Direct Craft consumption; no local button toolkit. Unsupported Send stays disabled. |
| Host egui text, fields, spacing and radii | One theme-owned alignment helper using resolved `Env::of(ui).tokens` | `EguiStyle::Theme` maps only mode and panel/window/field fills. It does not align typography, ink, padding or control radii. This missing host alignment caused the prior mixed appearance. |
| Earlier Sign inputs: 270/300 columns, 48 rails; panel head 53, body 18x16; document bar 67 | App-owned composition dimensions beside the theme, scaled from text/control metrics | Recompare against the selected Unified measurements above. Keep unequal supporting columns and compact rails. Adapt narrow layouts without losing primary content or reachable controls. |
| System preferences | Existing `SystemReader`, `ModeChoice::System`, `ContrastChoice::System`, `MotionChoice::System`; native DPI | Craft resolves both modes. High contrast can repair pins; standard pinned values still need explicit pair checks. Do not infer 200% from a requested zoom value. |

Pinned source locations: `crates/theme/src/{theme,app_sizes,format,derive,resolve}.rs`; `crates/ui-contract/src/runtime/env{,/root}.rs`; `crates/ui-contract/src/runtime/egui/style.rs`; `crates/ui-widgets/src/buttons/{mod,button}.rs`.

## Composition corrections and invariants

- Request must contain existing recipient-name entry/list, invitation message, local destination note and review. At inventory time these were in Tools and Request was mostly empty; stage 4 moves them into Request.
- Tools retains field creation, page ordinal, kind and supported recipient assignment. No new email/removal/geometry/provider semantics are implied. Existing kinds remain Signature/Initials/Date.
- Centre gains document title, device-local state and clear metadata-only warning. Hash and local draft path move into expandable details, including review diagnostics where appropriate.
- Current absent autosave error does not prove an initial save: `with_autosave` only sets a path. Do not show Saved until an actual successful write/reopen/retry is evidenced.
- Preserve `preparation.rs`, review invalidation, failed-save close blocking, retry and explicit Resume/Discard. No upload, provider call, ownership locking or imported PDF changes.
- Preserve exactly: `Preview metadata only — PDF rendering is not available in this build`.
- Keep unsupported rendering/page-count/outline/recent-request service capabilities explicit. Do not imitate the prototype's simulated paper or later workflows.

## Required proof for stages 2–4

Theme: native light/dark samples, visible keyboard focus, standard/high contrast pairs, reduced-motion/system preference plumbing and actual native DPI. Record asset provenance for any first-party theme data.

Sign: matched 1440x1000 logical prototype/native captures with paired trees; hierarchy and colour/spacing/shape comparison; functional/lifecycle tests. The earlier `/mnt/sata/linchpin-theme-correction/prototype/desktop.png` and paired tree depict Sign v2 and qualify its journey only. Use the pinned Unified reference for layout comparison; its drafting content and the Sign prototype's simulated PDF/service actions remain design-only differences.

Composition: assertions about matching icon-only strips with meaningful names/tooltips, supported destinations, selected state distinct from focus, Request versus Tools membership, retained input and field kind, hidden-body exclusion, real focus on collapse/resize, narrow and 200% usability. Run focused tests/clippy/format/layers and relevant WASM/asset checks. Existing integration tests must be updated to reflect recipient entry in Request while independently checking field state in Tools.

Independent read-only theme/API and visual-spec agents supplied this inventory. No design acceptance follows from this stage; implementation and rendered evidence are next.
