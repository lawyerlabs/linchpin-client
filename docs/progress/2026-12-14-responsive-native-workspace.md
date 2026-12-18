# Responsive native workspace

Extends `linchpin-workspace` with a single-surface small-window composition shared by Sign and Admin. Desktop panes and persisted widths remain independent of mobile destinations. Existing Craft toggle buttons provide labelled icon destinations, pressed state, native focus and standard keyboard operation. The dock wraps at the current text size; compact document actions keep form space available.

The owner requested review of the first-party `app-linchpin` UI. Its bottom dock, full-width task content and secondary menu informed the arrangement; no web implementation, assets or unsupported destinations were copied. Current source differs from its older showcase/ADR in the particular dock destinations, as recorded in `linchpin/docs/ui-foundation/responsive-native-workspace.md`.

Verification: 42 focused tests passed serially (5 Admin, 5 Sign unit, 27 Sign integration, 5 workspace), all-target Clippy passed with warnings denied, formatting/whitespace passed, native binaries/probe built and the Sign library WASM check passed. New/updated UI coverage exercises mobile keyboard destinations, fully visible focused input with enlarged text, pending input/field retention, desktop pane restoration, actual failed saves and close protection, Retry and Resume/Discard gating. Existing model/recovery tests remain; none were removed, ignored or skipped. The baseline parallel harness settling limitation remains; parallel success is not claimed.

Native evidence is kept outside Git at `/tmp/linchpin-mobile-native/verified/`, with screenshots paired with finalized Sign AccessKit trees or Admin platform AT-SPI trees. This is synthetic local-only evidence, not provider, account, phone or production qualification. The design record lists the final native run results and acceptance limits.

No application model, dependency pin, workflow, font asset or persisted preference schema changed. This work is a separate local branch based on #206 and is not part of that desktop PR. Owner visual acceptance, Windows/macOS and end-user screen-reader qualification remain open. No push, merge, release or deployment is included.
