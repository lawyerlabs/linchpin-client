# Responsive native workspace

Extends the approved Geist workspace in `linchpin-workspace`, using the same Craft controls, tokens and app-owned task state. Scope confirmed by the owner: responsive native windows first. This is not Android, iOS or mobile-browser support.

## Composition

Wide windows retain independently open Start/End panes and the centre. Existing compact windows retain their pane-replacement behavior. Below the shared primary-content minimum plus two rail widths, the shell instead offers one full-width surface and a labelled bottom destination bar: Workspace, Navigate, Tools. This threshold follows text/control scale and does not depend on remembered desktop pane widths.

The destination bar uses the existing Craft labelled toggle buttons, with their pressed states, ordinary Tab/Shift+Tab and Enter/Space keyboard handling and disabled-state behavior. On entry, real focus moves into the bar; destination changes are announced. Hidden surface controls are absent from the accessibility tree. No extra application rail, account model, UI toolkit, dependency or persistence schema is added.

Sign keeps document identity, local save status and recovery controls above every surface. Review remains prominent; Add/Close and layout controls are in Document actions. Navigate presents the request's recipients/message and document information; Tools presents field tools and request status. PDF preview remains explicitly metadata-only. Resume/Discard and close confirmation return to Workspace and disable other destinations until resolved.

Admin opens the current task on Workspace, its task list on Navigate and task details on Tools where that capability exists (currently System & backups). Choosing a task returns to Workspace and focuses its heading. Availability failure/retry and backup uncertainty remain model-owned.

## Invariants

- Switching a surface cannot clear input buffers, change the selected document, submit a request or start a service operation.
- Mobile surface choices are session-only and do not overwrite desktop pane widths or open states. Returning wide restores the desktop choices.
- Persistence failures and close protection remain reachable on every Sign surface.
- Content scrolls within the remaining height; primary navigation stays outside that scroll area.
- Tokens and native text scaling govern dimensions. No font or renderer is simulated.

## Review of the incumbent UI

The approved three-column reference gives each region a clear responsibility. Existing native Sign retains that hierarchy but its header gives secondary actions too much prominence. Admin's icon rails reduce task width in its scaled compact view. Mobile removes permanent rails and consolidates document actions. Desktop appearance remains unchanged by this extension.

The owner also requested review of the first-party `app-linchpin` UI. Its `MobileTopBar.svelte`, practice-navigation ADR and mobile showcase establish a bottom dock, full-width task content and secondary menu. The current implementation differs from its ADR/showcase: Today/Board and optional Ask precede Search/Menu, whereas the older capture shows Today/Matters/Add/Search/Menu. We reuse the layout principle, not those unsupported destinations, source code, assets or capability assumptions. The native shell retains its own Craft controls and Geist tokens.

## Verification

Verification results and native evidence paths are recorded in the progress fragment for this change. Narrow native window evidence does not establish software-keyboard, touch, safe-area, browser or mobile-platform qualification. Windows/macOS and end-user screen-reader qualification remain separate acceptance work.

### Final local evidence

- 42 tests passed serially across Admin, Sign and the workspace; all-target Clippy with warnings denied, formatting, whitespace checks, native binaries/probe builds and the Sign-library WASM check passed.
- Sign: `/tmp/linchpin-mobile-native/verified/sign/report.json`. Native cases are light at 320×760, dark at 390×760 and dark at 390×760 with verified 150% OS text scaling. Each retains pending recipient input across Tools/Navigate, produces a real filesystem save failure, blocks close with Retry focus and successfully retries both recipients. Every captured PNG has its finalized AccessKit JSON. The enlarged focused input retains its full 44-point control height; labels remain readable.
- Admin: `/tmp/linchpin-mobile-native/verified/admin/`. Light/ordinary and dark/actual 150% OS text scaling use 390×760 windows with platform AT-SPI trees. Task selection, Tools, failed availability check, return to Workspace and Retry preserve the result and explicitly unverified backup state.
- The secondary Sign actions trigger is an accessible icon button opening the existing native menu; compact geometry keeps Review and the menu on one row. Native captions and tight token spacing let the dock retain readable labels at 150%; narrower combinations may wrap instead of shortening them.

Captures are local review artifacts outside Git. They do not establish owner acceptance, Windows/macOS behavior, end-user screen-reader behavior or phone/browser support. No live firm service, account, provider operation or client document was used. No additional visual polishing is included in this pass.
