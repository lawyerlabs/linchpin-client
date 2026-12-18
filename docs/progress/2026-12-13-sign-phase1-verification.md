# Sign Phase 1 integration verification

Integration base: `897db340b` on `linchpin-apps-dev`. Work remains local.

Draft ownership and native preview are integrated. Review found and fixed three preview
issues: the rendering placeholder claimed to be a rendered image; the fallback notice
was absent while waiting for the first image; and asynchronous preview errors were not
announced. The rendered-image test now checks the Image role, and a new regression
checks the unreadable-PDF live announcement. Status is laid out before the page canvas
so it remains visible in narrow windows and at native 2x scale.

The preview dependency is native-only. The native evidence example reuses the existing
finalized-tree support and a real eframe window, with egui input events and native X11
scaling. It needs no extra egui_kittest rendering feature. Its scale assertion prevents
requested scale being mistaken for observed scale.

## Checks actually run

- `cargo fmt --all --check`: passed.
- `cargo clippy -p linchpin-sign -p linchpin-workspace -p linchpin-admin --all-targets --locked -- -D warnings`: passed.
- `cargo test -p linchpin-sign -p linchpin-workspace -p linchpin-admin --locked`: passed;
  Sign has 8 unit tests and 49 integration tests, Admin has 4 integration tests, and
  Workspace has 1 integration test.
- `cargo check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked`: passed.
- `git diff --check`: passed.
- Existing signing-service `go test -count=1 ./...`: passed against synthetic stubs.
- Added preview dependency licence identifiers were inspected against Craft's allowlist;
  sources and versions are recorded in `docs/dependencies/sign-preview.md`.

Logs: `<scratch>/tmp/claude-1000/p1-gates/{clippy-final,test-final,wasm-final}.log`.

## Native evidence

Durable local evidence root: `~/.local/share/linchpin-evidence/sign-phases-2026-12-13/`.

- `sign-137-evidence/`: preserved earlier two-process normal-exit/crash ownership runs.
  The blocked, choice, resumed and discarded captures and finalized trees were inspected.
  This preservation/review is not a fresh two-process rerun on the integrated preview.
- `preview-native/`: 11 new native runs, paired PNG/finalized tree JSON. Light and dark
  at 1x, 1.5x and 2x; narrow; keyboard page/zoom/focus; rotation; crop; unreadable PDF.
  Manifest commands, exit statuses and binary sha256 are retained with the captures.
  Observed scale matches requested scale in every run. Keyboard reaches page 2, announces
  zoom and moves actual focus. Unreadable input exposes and announces the error with no
  image. Representative screenshots and every final tree were inspected.
- Earlier `preview-native-attempt*` directories are failed/superseded evidence, retained
  for diagnosis. They must not be cited as final acceptance.

These checks establish Linux synthetic native rendering and AccessKit behavior, not
screen-reader/platform-adapter qualification, Windows/macOS native behavior, live
provider compatibility or production permission. Known backend assumed-page-size and
accessible-page-content limits remain. Sending is still unavailable in Phase 1.

Next: integrate the reviewed #164 model work, then finish placement UI, mapping and
native acceptance. #105's separate PDFCraft host gate remains open by owner direction.
No push, PR, issue closure or deployment is claimed here.
