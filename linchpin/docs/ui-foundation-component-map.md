# Native UI foundation: pinned component map

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../../docs/adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

Stage 2 API map; API inspection is not build or accessibility qualification. Authority: [shared workspace standard](../plans/workspace/shared-workspace-standard.md), [Sign journey](../plans/workspace/linchpin-sign-user-journey-design.md), [approved prototype](../plans/prototypes/archive/linchpin-sign-workspace-v2.html).

Canonical Sign dependency revision: Craft `21804e1e7e523b7d17d6ad6b80d401eee3e14320`. Consume `craft-ui-shell` reexports rather than adding every component crate. Keep current egui and wgpu pins. The preserved PDF frontend now compiles at these same pins; see [compatibility evidence](ui-foundation/compatibility.md). The original experiment keeps its original pins.

## Existing primitives and ownership

| Required interaction | Pinned source/API | Adoption boundary |
| --- | --- | --- |
| Install theme/runtime | `crates/ui-contract/src/runtime/install.rs`: `InstallSpec::new(ShellInfo, Arc<dyn WindowSystem>)`, `install(&Context, InstallSpec) -> Result<(), InstallError>` | Install once; propagate failure. Existing native eframe chrome remains. Do not invent window-management capabilities. |
| Theme configuration | `InstallSpec::looks(impl Into<StyleReplacements>)`, `.system(SystemReader)` | Respect system appearance and framework tokens. Exact overrides need source/build verification; prototype colours do not justify hard-coded colours. |
| Recipient entry | `text::TextField::new(label, Bind::bound(&mut String))` | Draft input remains UI-owned until Add recipient calls the existing model method. |
| Ordinary actions | `crates/ui-widgets/src/buttons/button.rs`: `Button::new(label)`, contract `Props::enabled`, `Show::show` | Replace matching buttons, retain original enabled predicates, mutation methods, hover explanations and focus handling. |
| Start tabs | `crates/ui-widgets/src/tabs/strip.rs`: `TabStrip::new`, `.shown`, `.keeps_focus`, collection `show_items` | Request/Pages supported bodies only; unavailable Outline must not become a functional-looking placeholder. Verify collection event and keyboard behavior before adoption. |
| Collapsible supporting column | `crates/ui-panels/src/docking/dock_column.rs:237,262`: `DockColumn::new(label, dock, &Column<P>, &PanelSpec)` and `show_groups` | Not a fit for standalone simple side content: needs dock model, group geometry, drag/drop bands and panel specs. Keep existing egui side panels; collapse through existing Craft buttons and app-owned visible state rather than adding full docking. |
| Tool rail | `crates/ui-panels/src/rails/tool.rs`: `ToolRail` | Tool-slot rail is not automatically a generic content panel; do not force app content into unrelated abstraction. |
| Status announcements | `runtime::access::announce` | Retain persistent textual status and autosave errors. Announce changes without repeatedly stealing focus. Verify existing live-region behavior before replacing it. |
| Native shell hooks | `shell::embed::{before_input,before_ui}` | Existing PDF proof demonstrates calls, not compatibility at Sign revision. Verify host contract and avoid redundant shell. |

## Sign invariant map

Source: `apps/sign/src/ui.rs`. All persistence remains in `preparation.rs`; this task changes presentation, not draft ownership.

- `open_path`: local PDF load and digest-based draft path; block replacement after autosave failure; existing draft requires explicit choice.
- `resume`: restore message/destination only after successful reopen; failed reopen preserves choice and focuses Discard.
- `retry_save`: preserve exact success/failure outcomes.
- `discard_for_choice`, `request_close`, `delete_and_close`: keep explicit destructive confirmation and repeated unsaved-edit guards. Closing document and closing window have distinct semantics.
- `edit` / `after_edit`: accepted mutations invalidate review and clear only recovered save errors.
- `review`: render actual immutable snapshot; no Send/provider interaction.
- Existing focus destinations: Resume, Discard after resume failure, Cancel for delete/close confirmation.
- `PREVIEW_FALLBACK` stays exactly `Preview metadata only — PDF rendering is not available in this build`.

## Scoped composition

Start: Request setup and Pages metadata, one selected body; no invented outline capability. Centre: existing truthful metadata preview. End: field tools/properties. Move fitting existing controls only when tab/rail implementation lands; do not change recipient/field semantics. Status and recovery decisions remain reachable independently of collapsed supporting columns. Review snapshot remains read-only; changing preparation invalidates it.

Collapse/expand must retain edits, selected tab and field state within current workspace. Hidden bodies must not render focusable controls. Transition moves real focus to visible rail/expand control; expanding cannot strand focus. Increased scale and narrow windows must leave centre usable and tools reachable. No restart preference persistence or new collection/request backend is included.

## Outstanding verification

- Compatibility compilation passed in stage 1; theme setup uses `RootEnv.values.set(runtime::egui::style::EguiStyle::Theme)` to make retained egui surfaces follow Craft. Native appearance remains to be exercised.
- Tab collection source/events and DockColumn focus/state contract (before stage 6 implementation).
- Native keyboard, matching screenshot/tree, failed-save and close/reopen evidence (stages 3 and 6).
- Second actual PDF consumer experiment (stage 4), distinct from minimal API compile probe.

Until these gates pass, this map is design/inspection evidence only. Existing PDF comment/save timeout remains unresolved and must not be represented as fixed by UI reuse.
