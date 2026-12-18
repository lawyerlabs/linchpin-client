# Consolidated direction in native Sign and Admin

The approved [responsive direction](responsive-consolidation-brief.md) now has a native implementation in `linchpin-workspace` and both app consumers. The HTML study remains design evidence. This is a local implementation checkpoint, not a release or platform acceptance.

## Ownership and behavior

The shared shell supplies the inset rounded destination tray, using Craft's existing stacked icon/label toggle buttons, pressed fill, accessibility and keyboard focus. Existing theme roles supply surfaces, radii, spacing and elevation. `MobileView::select` keeps actual focus on a mounted destination during app-driven transitions. Pane identity is icon-only with an accessible name and tooltip. No new dependency, font binary, storage mechanism or widget toolkit was added.

Sign starts mobile windows in Prepare, with one Recipients/Fields selector. Optional message/destination inputs use a disclosure which scrolls into view when keyboard-focused. Document retains the integrated native PDF renderer and field overlays. Review presents the existing preparation snapshot without editing controls. Editing invalidates that snapshot through the existing model methods. Review survives a switch between desktop and mobile composition, while desktop pane visibility and widths remain independent. Save failure, Retry, draft ownership, Resume/Discard and close protection stay in their existing owners and remain reachable outside switched content.

The newer integration branch includes real PDF preview/placement and authorized Admin AI views. These capabilities were retained rather than adopting the study's obsolete renderer-unavailable fallback. The integration update was a local merge into this unpublished feature branch to preserve the existing responsive commits and checkpointed refinements while composing the current supported apps. This departs from the usual preference against integration merges for conflicts alone: it brings required capabilities into the implementation base. No remote merge or publication occurred.

Admin uses Task/Navigate/Evidence and retains the authorization boundaries of its service views. Availability and backup readiness remain separate. Both window compositions now complete pending fixture checks in the same frame path; this fixes an integration case where mobile AI activity could remain Loading after the early mobile return.

## Verification

Using optional Geist inputs at `CRAFT_FONTS_DIR=/mnt/sata/linchpin-craft-fonts` and the existing validation target:

- Serial tests for `linchpin-workspace`, `linchpin-sign` and `linchpin-admin`: 98 passed (5 shared shell, 8 Sign unit, 74 Sign integration, 11 Admin integration). Tests cover retained input, actual focus, desktop pane choices, review read-only state and invalidation, placement/reopen geometry, close protection, recovery and mobile AI retry.
- Both native apps and Sign's `native_probe` built with `--locked --offline`.
- Formatting and whitespace checks passed. All-target Clippy and Sign library WASM checks are recorded in the progress fragment for this change.

The final Linux confirmation batch includes 20 Sign PNG/tree pairs: wide light/dark at 1440; Prepare, Document, Fields, Review, failed save and recovery at 320 light, 390 dark and 390 dark with **actual GNOME 150% text size**. The native driver types unfinished input, changes destinations, adds/assigns/places a field, enters review, returns to editing, blocks a real draft write with a directory, attempts close, verifies Retry focus, unblocks storage and verifies both recipients were saved and the review was invalidated. It checks the finalized AccessKit tree with each capture. The renderer image exposes its explicit lack of document-text accessibility.

Admin confirmation uses the actual Linux AT-SPI adapter, wide and 390-width captures in light and dark/150%, service failure/retry and the separate unverified backup state. Adapter actions are not proof of keyboard or end-user screen-reader behavior; engine keyboard/focus behavior is covered by the integration tests. No real firm service or account was contacted.

Selected paired evidence is in [evidence/responsive-native](evidence/responsive-native/manifest.json). Full temporary captures and driver scripts are in `/tmp/linchpin-native-adoption`; command logs are `/tmp/linchpin-native-{build-final,tests-verified,clippy-verified,wasm-verified}.log`. The native probe is `apps/sign/examples/native_probe.rs`; fixture/model behavior is guarded by the app integration suites. Earlier failed captures are not acceptance evidence.

## Remaining acceptance

Windows/macOS adapters, end-user screen readers, native 200% system text and high-contrast operation are unqualified. Phone platform integration is outside this narrow-native-window pass. The design review is an adaptation to existing Craft controls, not pixel equivalence to the HTML. Sending remains unavailable. Backup recovery remains unverified. No public release, push, PR or deployment is implied.
