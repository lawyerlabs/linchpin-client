# Possible outer-workspace composition

Status: the assessment below preceded the owner selecting the full Sign task as a starting foundation and authorizing its native port. See [the native implementation record](native-full-task-implementation.md). The alternative document-side-panel option and any assistant/document-ownership changes remain unapproved.

The served accounting reference (`http://100.78.252.74:8896/accounting-ai-panel.html`) matches the repository's archived first-party artifact, SHA-256 `f1b9bc2d73a509c4a0cb015ff35d85adc5cfbacaba3a3c86de0c3f9e3eee3c71`. Browser captures with accessibility trees and measured region geometry are retained at `<scratch>/linchpin-theme-correction/accounting-composition-assessment/` for closed, conversation-open and 800px-wide states. These are simulated reference states, not a real assistant integration.

## What the reference changes

It adds global navigation, a primary task surface, a separate 48px edge rail and a 360px contextual panel. These are outer-workspace roles. Sign currently owns its toolbar, status, Request pane, metadata surface and field-tools pane directly inside `SignApp::ui`. Its theme can be reused, but its composition is not already a drop-in arbitrary panel or hosted document component.

At the reference's 1280px shell width, global navigation (220), contextual panel (360) and rail (48) leave 652px for the primary task. Nesting Sign's Request (288) and field tools (320) inside that leaves only 44px before the document surface's padding. At the measured 800px viewport, the outer reference itself leaves only 172px for its main surface. The lack of horizontal overflow does not establish usability. A usable native composition needs explicit region arbitration rather than nested fixed columns.

## Options when a product decision is made

| Intended role | Work needed / assessment |
| --- | --- |
| Sign as a full task destination within an outer workspace | Recommended starting point if the outer shell is adopted. Preserve Sign state while changing destinations. Collapse global navigation during preparation; arbitrate field tools and contextual assistance in one supporting region, or replace the task view at narrow sizes. Avoid simultaneously exposing every panel. |
| Signing tools as a supporting panel beside a Docs/PDF-owned document | A larger integration, not a layout-only port. Specify which app owns the document and how Sign receives an immutable version/digest and returns preparation metadata. Bind fields/review to that exact version and invalidate review after relevant changes. Do not give Sign a second editable document model or imply page-accurate placement before a real renderer/geometry contract exists. |
| Sign remains standalone; applications share only visual language | Current supported delivery. Theme and proven pane behavior remain useful; no outer-shell abstraction is required. |

The first option does not require that every product always has a document in the centre. Lists, request history and other approved task surfaces can occupy the primary region. The second option permits Sign-related controls outside that region but needs explicit workflow and ownership decisions. Neither follows automatically from adopting the reference's visual language.

## Bounded implementation sequence after selection

1. Name the global destinations, primary task surfaces and contextual destinations. Decide whether field tools and assistance can coexist or replace one another, and which actions stay global. Specify full-width and narrow fallbacks with real content.
2. Separate Sign's existing presentation methods from its top-level region placement inside the app. Keep preparation, draft persistence, explicit reopen choices, review invalidation and close protection in their current owners. Hiding a task is not closing or discarding its document.
3. Let the selected native host own the viewport's toolbar/status and region visibility. Use fitting pinned Craft composition APIs only after inspecting them; no docking/canvas capability is inferred from crate names. Keep document interaction app-owned. Demonstrate a second consumer before extracting a shared crate.
4. Verify region switching, retained unsaved input, real focus restoration, accessible context/status, long lists, narrow sizes, enlarged text and save failures. Add a versioned document handoff contract only if the supporting-panel option is chosen.
5. If assistance is later approved, separately define explicit context/attachment scope, authorization and disclosure before any network transfer or document mutation. A panel that follows a page must not silently acquire every document. No assistant controls are introduced by this correction.

The required theme architecture is already useful. The missing work is host composition, region policy and possibly a reviewed document handoff. Generalized slots, a global shell service or a new `linchpin-ui` crate before that decision would encode guesses. This assessment intentionally leaves those choices open.
