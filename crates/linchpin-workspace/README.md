# Linchpin Unified workspace

Sign, Share and Admin draw their native window frame with this crate. The
frame follows [DESIGN.md](../../DESIGN.md) and the
[workspace design brief](../../linchpin/docs/ui-foundation/workspace-design-brief.md).
It uses the pinned Craft controls and the Linchpin theme tokens only.

## What this crate owns

| Part | Functions |
| --- | --- |
| Regions: logical Start, centre and End, with pane and rail widths, narrow and mobile fitting | `Shell`, `Layout`, `Region`, `Side`, `responsive` |
| Headers: Start identity, side panes and centre item | `start_header`, `pane_header`, `pane_title`, `pane_icon`, `centre_header` |
| Strips: icon-only destinations for Start and End | `strip`, `compact_strip`, `icon` |
| Footer: Settings, pane widths, and the account when signed in | `start_footer` |
| Actions: the primary action and secondary actions in the centre header | `primary_action`, `secondary_action` |
| Pane behaviour: collapse, focus restoration, remembered widths | `pane_toggle`, `pane_body`, `contains_focus`, `preferences` |

## What apps supply

Apps supply only content and actions:

- the app name, pane bodies and the work in the centre;
- strip labels and icons, and which destinations exist;
- the item title, its state text and the actions with what they do;
- the signed-in account, when one exists, and the app's settings.

Apps do not draw their own window-level headers, toolbars or status bars, and
do not hard-code colours, sizes or fonts.

The crate is a rendering boundary. It calls app views synchronously in the
native frame. It does not own an eframe event loop, call services, or persist
product data. It depends on no app crate.

## Add a consumer

1. Add `linchpin-workspace` as a workspace path dependency. Install Craft and the
   Linchpin theme the same way the native Sign and Admin apps do.
2. Resolve `Shell::of(ui)` at the start of the app's frame. Use `fits_start` and
   `fits_both` to choose continuous panes or rails. Pass the two sides and
   center presentation in a `Layout`, then call `Shell::show`.
3. Render app content in the `Region` callback. Use `pane_header`,
   `pane_icon`, and `pane_toggle` for icon-only pane chrome. Use `strip` for named icon
   tabs. When an expanded pane moves into the central area, give its
   `pane_body` the same unique scope ID in both locations. Render that body
   only once per frame. This keeps its scroll and widget state.
4. Keep selection and open/closed state in the app. When the layout changes,
   use the shared focus helper to detect where focus was and restore it to a
   visible control. Keep labels and icon names stable across the transition.
5. Run native keyboard, resize, and accessibility checks. At each tested
   width, confirm the primary task remains usable or has an explicit route
   back from the supporting view. Pair screenshots with accessibility trees.

The current adapters are [Sign's eframe view](../../apps/sign/src/ui.rs) and
[Admin's eframe view](../../apps/admin/src/ui.rs).
Sign maps document preparation and field tools to the shell, including its
draft recovery and application switcher. Admin maps task navigation and
System & backups details to the same shell. Admin's synthetic service retry
and its verified/unverified states stay in the Admin model.

## Check a change

From the workspace root:

```sh
cargo fmt --all --check
cargo test -p linchpin-workspace -p linchpin-admin -p linchpin-sign --locked
cargo clippy -p linchpin-workspace -p linchpin-admin -p linchpin-sign --all-targets --locked -- -D warnings
cargo check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked
```

The Sign integration suite covers task input retention, field selection and
focus, review invalidation, and failed-save recovery. The Admin integration
suite covers both appearances, narrow replacement, pane focus, and synthetic
failure and retry. The separate CI change makes shell-only edits trigger
both consumers' native workflows.

## Geist refinement

The dock-column token supplies both default side widths (296 logical units at normal text size); the 8-unit difference from the browser's 288-unit Start pane is an intentional native adaptation to the existing shared size role. User widths layer above that default in text-relative units. Existing egui panels perform drag resizing; Layout exposes keyboard-operated Start/End width sliders and Reset pane widths. No arbitrary docking or parallel controls are introduced.

Presentation values are scoped by application and stable task key in Craft's SettingsStore. Craft owns platform paths, atomic writes, backups and concurrent-file merging; layout validation rejects unsupported dimensions/version state. The Sign/Admin native entry points enable storage; library/test constructors remain isolated unless explicitly enabled. Configuration failures retain session state and show a non-blocking explanation. Automatic constrained-window replacement does not overwrite remembered desktop visibility.

The approved responsive direction is the [consolidated brief](../../linchpin/docs/ui-foundation/responsive-consolidation-brief.md) and its linked study. Native Sign retains the integrated PDF renderer and field placement controls, including its explicit unsupported-build and rendering-failure states. Admin retains its authorized service views. Account controls require an actual authentication capability. Existing product recovery remains model-owned.

## Small native windows

`Shell::is_mobile` selects a single-surface composition from the current text/control geometry, independently of desktop pane widths. Keep a `responsive::MobileView` in the app's presentation state, call `fit`, reserve its `navigation` bar and render the returned `Surface` through `Shell::show_mobile`. Products supply three destination labels/icons and decide whether contextual content is available. Sign maps the session surfaces to Prepare, Document and Review; Admin maps them to Task, Navigate and Evidence. Craft ghost toggle buttons use stacked icons and labels, a soft pressed plate, and native keyboard focus inside one inset rounded tray. Geometry and elevation come from existing theme tokens. Labels wrap when enlarged text needs more room. App-driven transitions use `MobileView::select` to retain actual focus on the selected destination.

Mobile destinations are session state, separate from persisted desktop pane choices. Keep document identity, save errors and recovery visible outside the switched content. The app continues to own document/service operations and unfinished inputs. This supports narrow native windows; phone platform integration is not included. See the [responsive composition record](../../linchpin/docs/ui-foundation/responsive-native-workspace.md).

Sign starts with preparation. Recipients and Fields share one section selector, optional message/destination inputs use a disclosure, and review shows the model snapshot without editing controls. Entering or leaving review does not overwrite desktop pane visibility or widths. The native PDF view remains available through Document, with field editing owned by the existing preparation commands.
