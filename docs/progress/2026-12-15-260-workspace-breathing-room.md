# Issue #260 workspace breathing room

The shared `space.pad.regular` token moved from 12 to 16. This is the narrowest shared adjustment: it gives workspace headers and pane bodies more edge separation without changing app-specific layouts, dock widths, controls, section cadence, or the established type scale.

`/impeccable layout` and `/impeccable typeset` assessments found the current type system and 8/12 internal rhythm appropriate for the dense operational workspace. `space.gap.section` remains 12 and all typography tokens remain unchanged. The change affects Sign, Share, and Admin through their existing shared shell consumption.

Focused checks passed with the stable Rust toolchain through `scripts/cargo-local.sh`: `cargo test -p linchpin-theme --locked` and `cargo test -p linchpin-workspace --locked` (8 integration tests), plus `cargo fmt --all --check`, `git diff --check`, and Impeccable layout/type detector scans (both empty).

No fresh native capture was produced for this token-only change. The current 390×650/150% Share acceptance evidence must be re-captured before treating the added outer inset as final visual acceptance. No release, deployment, merge, or issue closure occurred.

CI follow-up: at 16 the mobile destination tray wrapped to two rows in the 260pt logical width (390×650 at 150%), covering the focused Sign recipient field. The tray's outer side margin now uses `space.gap.item` (the tray is centred), keeping one row. The native Admin AI probe now installs with the unwatched OS-appearance reader, as the Admin tests do, so watcher repaints no longer exceed the harness step limit.
