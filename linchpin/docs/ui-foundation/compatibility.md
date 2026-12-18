# Shared native UI compatibility

Stage 1. The implementation branch is stacked on Sign PR #134, not the older stacked Sign branch. The owner authorized completing the six stages with local commits; merging, publishing and production remain outside this work.

## Candidate

Use canonical Craft `21804e1e7e523b7d17d6ad6b80d401eee3e14320` and patched egui `c4550042e06a4bb43b2c453464b21e247e295dff` and winit `3fd7ae64762f82a73b78bd24f453f82c4291067d` already pinned in the Sign/Docs workspace. All Craft dependencies use that single revision. Sign retains eframe 0.37, wgpu, AccessKit, X11 and Wayland. `craft-ui-shell` reexports theme/runtime, widgets and panels; `craft-host` and `craft-window` supply the concrete `InstallSpec` inputs. These crates were already resolved transitively; the root lock change only adds Sign's dependency edges.

The separate PDF frontend uses the same candidate pins and retains its glow renderer. Its process protocol and persistent PDFCraft backend remain unchanged at their original pins. Renderer equality is not required for shared egui controls. An application-crate dependency or common document engine is not introduced.

## Preserved experimental consumer

`investigations/shared-ui/pdf-native` is an independently buildable copy of the first-party native proof from `investigate/pdf-ui-boundary` commit `db14e669d`. `src/main.rs` and `src/backend.rs` retain the original proof implementation; the manifest selects the compatibility candidate. Original work/provenance: the Linchpin PDF boundary investigation, licensed under this repository's MIT OR Apache-2.0 terms. No third-party assets or fixtures are added. The original worktree, running proof and evidence paths are not modified.

This isolates the frontend pin change from Sign UI adoption and from imported PDFCraft. It does not promote the experiment to a shipping app. Original native Add comment timeout, incomplete comment/save/close sequence, recovery and document accessibility limits remain open.

## Verification

Passed on 2026-12-13:

- `cargo check -p linchpin-sign --offline` (Sign source unchanged).
- `cargo check --manifest-path investigations/shared-ui/pdf-native/Cargo.toml` (actual copied frontend, including Craft button/runtime calls).
- `cargo fmt --all --check`, `cargo xtask layers` (22 crates, no violations), `git diff --check`.

The first PDF attempt retained its original winit patch and failed in eframe (`activate_with_token` missing). Aligning winit with the existing Sign/egui pin resolved it, without consumer API changes. This frontend pin move is isolated in the compatibility commit. Both intended frontends compile; there is no material migration gate. Builds report existing unused manifest/patch warnings; the newly declared Sign shell dependency remains unused until stage 3.

Build logs are outside Git under `<scratch>/tmp/opencode/linchpin-ui-*-check.log`. Compilation is not native accessibility, screenshot or lifecycle proof. No workspace pin moves or imported-source changes occurred.

## Configuration dependency follow-up

Native inspection required naming Craft's existing `ModeChoice`, `ContrastChoice` and `MotionChoice` to respect system preferences rather than `RootEnv`'s fixed-light defaults. Declare `craft-theme` directly at the same immutable revision in both consumers. Add Sign's existing workspace `egui_kittest` as a dev dependency for keyboard/lifecycle regression proof. No package version or pin upgrade is involved. `cargo check -p linchpin-sign --all-targets --offline` and the copied PDF frontend check both pass with these dependency declarations. UI source adoption remains a subsequent change.
