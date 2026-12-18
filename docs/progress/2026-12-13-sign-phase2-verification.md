# Sign Phase 2 placement checkpoint (#164)

Base: pushed Phase 1 `3183a373d`. Branch: `feat/sign-164-placement`.
All Phase 2 changes remain local. No provider call, invitation, PR or deployment
is established by this checkpoint.

## Stage commits

1. `f061cd1bb`: validated page/crop/rotation/UserUnit geometry; displayed minimum
   24 by 12 pt, finite rectangles, page containment and 0.01 percentage-point tolerance.
2. `c3a155356`: draft v2, legacy drafts load unplaced, unsupported versions cannot
   be reopened, overwritten by autosave or discarded; placement commands invalidate review.
3. `5f1136df9`: native pointer placement/move/resize, keyboard movement/resizing/delete,
   numeric position controls, recipient names, real focus and live announcements.
4. `030a25e42`: reviewed coordinates and assumed-size notice; placement/assignment
   save/reopen checks over twelve original synthetic PDF geometry cases.
5. `7404b5e1a`: reviewed fields map to 1-based pages and displayed-crop percentages;
   edge rounding preserves containment. Shared Rust/Go fixture and real-handler,
   durable-state/stub-provider round trip. Provider coordinate literals use two decimals.
6. This change: native evidence probe, final verification and evidence record.

## Review and checks

A separate GLM 5.3 Flash source review through OpenCode inspected geometry, migration,
commands, focus/keyboard handling, review invalidation, Rust mapping and Go round trip.
It reported no blocking defects. It did not run tests or qualify a live provider.
The reviewer rechecked its claims against source and existing test results.

The signing-service `go vet ./...` and `go test -race -count=1 ./...` passed.
`gofmt -l .` returned no files. The new native-placement handler test performs zero
provider distributions and verifies saved/reopened fields and two-decimal wire literals.
The pre-existing PDF-host integration test requires `LINCHPIN_PDF_HOST_BIN`; absence
of that binary does not pass #105 or make PDFCraft integration part of this phase.

`cargo fmt --all --check` and workspace all-target clippy with `--locked -- -D warnings`
passed. Sign all-target clippy also passed after the final evidence-probe change.
The final native probe build passed. `cargo test --workspace --locked` passed,
including Sign's 8 unit and 70 integration tests. The first broad test invocation
was terminated during compilation (exit 143, no test result); the resumed invocation
completed with exit 0. Both required WASM checks passed without warnings:
`cargo check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked` and
`cargo check -p linchpin-share-workflow --target wasm32-unknown-unknown --locked`.
`git diff --check origin/linchpin-apps-dev` passed.

Check logs are under `<scratch>/tmp/claude-1000/sign-164-geometry-proof/`:
`final-clippy.log`, `probe-clippy.log`, `final-workspace-test-resumed.log`,
`final-wasm.log`, `final-share-wasm.log` and `final-go-race.log`. The durable
evidence directory below also retains copies of these logs.

## Native evidence

Durable local evidence: `~/.local/share/linchpin-evidence/sign-phase2-20261213/final-theme/`.
All seven runs exited successfully: light/dark at 1x, 1.5x and 2x, plus 640 by 1000
logical points. Each pairs a PNG with a finalized accessibility tree; all seven PNGs
and trees were inspected. `manifest.json`, `inspection.json` and `binary.sha256`
record commands, exit statuses, observed scale/theme, review/focus checks and hashes.

The probe drives the actual Unified-shell window through injected egui events:
recipient/field assignment on a rotated, cropped second page, keyboard movement,
Shift+arrow resizing, pointer movement, review, save/reopen, explicit Resume,
fresh review and real overlay focus. Placement is unchanged across reopen.
The narrow run opens the supporting full-task screens, then returns to the page.
The visible label can clip inside a small rectangle; its complete recipient name
remains in the editable, selected, focused Button node. Automated UI tests separately
cover numeric input, Tab exit, Delete and focus restoration on second-page and
rotated/cropped fixtures.

The first Phase 2 matrix's dark-labelled screenshots were light: Craft's system
reader overrode egui's requested mode. Those captures remain as superseded diagnostic
attempts in the parent directory. The final probe pins its evidence host's root mode
and verifies the resolved panel token before capture; this tests both palettes, not
OS appearance-change delivery. The earlier Phase 1 dark screenshot was re-inspected
and is actually dark; its evidence is unaffected.

## Boundaries

Placement is allowed when the PDF backend assumes a page size; the tools and review
show an explicit notice to check it. Imported page text is not exposed as accessible
PDF content. Overlay names contain recipient names, with editable and selected state.
This app has no Sign translation harness yet; English feature text stays in text modules.
Numeric entry reports invalid rectangles; pointer/keyboard movement clamps to the page.

This phase prepares local drafts and maps reviewed fields. It does not upload, send,
prove provider geometry compatibility, enable real-user authentication, or qualify
Windows/macOS or a platform screen reader. #105's separate PDFCraft host gate remains
open by owner direction. #119/#108 and the remaining hosted workflow, authentication
and deployment gates are subsequent work.
