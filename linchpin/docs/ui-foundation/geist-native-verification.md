# Geist shared workspace: implementation and native evidence

## Scope and authority

Visual authority: local documentation commit `cf68be836` on `docs/workspace-design-brief`, containing the approved Geist concept and prototype archive. Native implementation is on `feat/workspace-geist`, originally based on `c7819dd78` and fast-forwarded to `da70a6d90` from `linchpin-apps-dev`, as explicitly authorized by the owner. Archive/design policy and native implementation are separate changes.

The [component map](geist-native-component-map.md) records ownership. Existing Craft theme/controls/focus/settings and egui panels remain the implementation. No parallel widget toolkit or document/session framework is introduced. The one added direct Craft dependency, `craft-settings`, uses the same existing immutable revision; no dependency version or pin moved.

## Delivered

- Optional external Geist regular/semibold fonts through CRAFT_FONTS_DIR, with bundled Inter fallback identified in Layout. No font binaries committed; notices and exact original-source hashes recorded. See [theme packaging](../../../crates/linchpin-theme/README.md).
- Shared token-derived default pane widths, bounded native drag resizing, keyboard width sliders and width reset. Widths are stored relative to body text size; both panes can remain open where space permits.
- App/task-specific arrangement through Craft SettingsStore. Craft owns platform paths, bounds, backups, atomic saves and concurrent merging. Invalid/future settings fail visibly to session-only presentation rather than overwrite newer data.
- Sign identity/navigation at Start, Layout at its footer, document actions and recovery in the centre header. No unavailable application-switching rail. Icon-only pane destinations retain names, tooltips, selection and focus. Supported request-status/field views remain reachable.
- Presentation choices survive restart. Automatic constrained layout retains separate desired desktop visibility; explicitly collapsed panes remain collapsed when returning wide. Layout recovery stays reachable at constrained sizes.
- Existing Sign Preparation and Admin ServiceAvailability implementations are unchanged. No account controls without authenticated identity, fake search, renderer, provider request or paper canvas is introduced.

## Verification actually run

With `CRAFT_FONTS_DIR=/mnt/sata/linchpin-craft-fonts` and `CARGO_TARGET_DIR=/mnt/sata/linchpin-admin-sign-shell-validation`:

- `cargo test -p linchpin-workspace -p linchpin-admin -p linchpin-sign --locked --offline -- --test-threads=1`: **38 passed** (4 Admin, 5 Sign unit, 24 Sign integration, 5 shell integration). No tests removed, ignored or skipped. The navigation regression now asserts absence of deferred app-switch destinations while preserving its input/recovery assertions.
- All-target Clippy for the shell, theme, Sign and Admin with warnings denied: passed.
- `cargo check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked --offline`: passed. This is library compatibility, not a browser product claim.
- Compilation of all three consumer/shell packages with CRAFT_FONTS_DIR unset: passed, exercising the no-Geist build path.
- Native Admin/Sign binaries and Sign native_probe built successfully; formatting and diff whitespace checks passed.
- The integration branch has no monorepo xtask package, so root `cargo xtask layers/assets/wasm` was not invoked there. Dependency inspection confirms neither shared crate depends on an app. The separate archive branch's root and delegated PDF asset checks passed. No workflow changed.

Parallel test runs exposed intermittent four-step settling failures from the pre-existing asynchronous system-preference reader, in different UI tests. The affected resize test passed in isolation, and the complete unchanged-assertion suite passed serially. This is a recorded parallel-readiness limit, not a claim that the parallel run passed. The short-height regression caught a real compact-header overflow after adding Layout; moving the permanently unavailable Send control out of constrained chrome restored the complete focused input and Review footer. Supported actions and recovery remain available.

## Fresh native evidence

Sign confirmation run: `/tmp/linchpin-geist-native/confirmation/` and `sign-report.json`. Four cases cover light/dark at ordinary and actual 2x native DPI. Each case exercises a synthetic local PDF, actual recipient autosave, a filesystem failure, blocked close with real Retry focus, and retry persisting both recipients. Ordinary cases also exercise the keyboard width control, collapse/reopen, process restart restoring the collapsed preference, and a 720-wide constrained view. Every PNG has the finalized native AccessKit tree captured with it. 2x DPI is distinct from OS text scaling.

Admin proof: `/tmp/linchpin-geist-native/admin-gnome/` with paired real-window PNG and Linux AT-SPI tree. Light uses ordinary text; dark uses an isolated GNOME-like session with verified 150% text scaling. Brand text bounds grow from 20 to 30 pixels and controls from 44 to 66. The fixture fails, Retry recovers, and backup readiness remains explicitly unverified. Earlier requested-scale runs without a GNOME session identifier were not counted as enlarged-rendering evidence. D-Bus activation receives the isolated settings paths before launch; no production identity/service was used.

Representative durable pairs:

- [Sign light](evidence/geist-native/sign-light.png) and [native tree](evidence/geist-native/sign-light.accessibility.json).
- [Sign dark at 2x DPI](evidence/geist-native/sign-dark-2x.png) and [native tree](evidence/geist-native/sign-dark-2x.accessibility.json).
- [Admin dark at verified 150% text](evidence/geist-native/admin-dark-150.png) and [platform tree](evidence/geist-native/admin-dark-150.accessibility.txt).

These pairs were visually/tree-inspected. Evidence scripts used private X servers, synthetic files and isolated configuration/data roots. Native instances and their private X servers exited after verification.

## Intentional differences and remaining acceptance

- The browser's illustrative document is not ported as a pretend renderer. Sign retains exactly `Preview metadata only — PDF rendering is not available in this build`.
- Current apps have no authenticated workspace/account model or supported search; those reference controls are omitted. Layout is a real presentation control at Start's footer.
- Both default native pane widths use the fitting dock-column token (296 at ordinary text size), rather than inventing a second size-token system for the browser's 288-unit Start width. Native body type remains 16 with accessible host-scale behavior.
- Craft's existing icon segmented control retains its selected fill/edge plus the shared underline. This is an explicit native adaptation, not a claim of pixel-identical tab styling. Its radio/checked semantics and keyboard behavior remain intact.
- Native owner visual acceptance, Windows/macOS execution and end-user screen-reader qualification remain open. Linux AccessKit/AT-SPI and unit tests do not substitute for them.
- No merge, push, upstream font publication, release or deployment is included.

## Fast-forward verification

The owner authorized updating the implementation branch before its local commit. The work was protected in retained stashes and a file-hash checkpoint under `/tmp/linchpin-geist-ff-71of4ytf`. The branch fast-forwarded through `913bcfe57` to the observed integration snapshot `da70a6d90`. The NOTICE append conflict was resolved by preserving both the incoming Share dependency notice and the Geist notice; the Cargo.toml append conflict preserved both craft-platform and craft-settings declarations at the same existing pin. Cargo.lock retained incoming packages and only the shell's two added dependency references. All 28 non-overlapping implementation/evidence files restored byte-for-byte before this record update. The 38 focused tests (serial), all-target Clippy with warnings denied, formatting and whitespace checks passed again against the updated base. No native UI/model source changed during reconciliation.
