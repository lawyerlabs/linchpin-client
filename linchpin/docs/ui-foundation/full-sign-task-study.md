# Full Sign task: outer-workspace study

The owner selected exploration of Sign as the full task in a broader workspace and subsequently authorized its native implementation. The [native port record](native-full-task-implementation.md) covers the production changes; this file retains the study rationale. This is a reviewable first-party offline design study, not native integration or approval of a new service. Open [the interactive study](../../plans/prototypes/archive/linchpin-sign-full-task.html). Production remains native Rust.

## Proposed region policy

- Global application navigation starts as a 48px rail. Opening navigation replaces task content and retains its inputs. Docs/PDF destinations are visibly unavailable in this study; no application handoff is simulated.
- Sign retains its Request setup and its primary document/task surface. Its metadata-only preview message is unchanged. No paper, rendering or placement fidelity is implied.
- Field tools and Request status share one 320px contextual pane with a 48px destination rail. Request status repeats existing local-state information to test contextual replacement; it is a design-study destination, not an approved new feature. No AI destination or network action is added.
- At widths insufficient for both supporting panes plus a useful primary surface, each supporting pane replaces the primary view. Only one supporting body opens at a time. Document return controls and persistent rails provide a route back. Increased text size triggers the same policy using a text-relative width budget.
- Save state stays above the task body, including when application navigation or a contextual destination is open. Error and retry actions are explicitly simulated and retain pending inputs. Review/recipient/field interactions are synthetic design affordances, not persistence or signing proof.

## Implementation implications after review

The current `SignApp::ui` still places its own top-level panels. A native port should separate those placement decisions from existing request, field and metadata presentation methods, then let the selected host allocate the regions. Keep Sign's preparation model, draft ownership, save/recovery, review snapshot and explicit close rules in their current owners. Hiding a task must not close, discard or transfer its document. The outer host must not duplicate Sign's toolbar/status or append another independent contextual column.

The study keeps Field tools/Fields distinct from the outer contextual destination strip. If future approved assistance shares that region, switching must preserve field selection, pending text and the correct return focus; define its explicit context/privacy contract separately. No generic shell crate or PDF ownership change is justified by this one study.

## Evidence boundary

Browser screenshots are paired with accessibility trees and measured region widths. The verification script is `investigations/shared-ui/verify_full_task.py OUTPUT_ROOT`; it exercises keyboard return, retained input, contextual replacement, narrow views, field-creation focus, enlarged text and simulated save-error recovery. This does not qualify native AccessKit, OS preferences, durable persistence, provider behavior or cross-app document handoffs. Owner review of the composition precedes the native port.

Provenance: authored in this repository using the existing Unified/Linchpin theme values and first-party region references. All embedded geometric SVGs are original study artwork. No external font, image, JavaScript dependency or network request is used by the artifact. Only synthetic Example names and message text are included.

Verified captures and browser accessibility trees: `/mnt/sata/linchpin-theme-correction/full-sign-task-study-final-proof/`. The study passes 25 browser checks at 1440px desktop, 640px narrow and 1440px with actual 32px root text (200%). The enlarged form's focused input is scrolled inside its supporting body. Light/dark captures are inspected; this is browser theme adaptation, not native system-preference evidence. Desktop primary width is 736px. The persistent design-study controls consume extra height at enlarged text; the form remains scrollable and the Review action stays reachable. Repository asset and diff checks pass; native builds/tests are not rerun because no Rust application source changes in this study.
