# PR #200: reconcile the Geist integration

The owner reported renewed conflicts after integration advanced to `10826be28`.
Merged that revision into `feat/sign-164-placement`; retained rollback branch
`backup/sign-phase2-pr200-before-geist-sync-20261213` at `668a810f1`.
Only this Phase 2 branch is being updated; Phase 3 work stays local elsewhere.

Resolved attribution and Sign UI/test overlaps by retaining both provenance sets,
current Geist theme/layout preferences and centre actions, ownership/blocked-draft
guards, native preview, placement commands and both sets of UI regressions.
The shared crates and infrastructure match incoming integration. No production
submission code or recipient-email/draft-v3 migration is included in this PR.
Cargo retains current integration versions; offline workspace update locked zero
new packages. Neither signing-service source nor preparation model changed.

## Checks on the resolved tree

- Formatting and diff checks against `origin/linchpin-apps-dev`: passed.
- Sign/workspace/Admin all-target Clippy with locked/offline and warnings denied:
  passed.
- Sign/workspace/Admin tests with locked/offline: passed, including 8 Sign unit,
  71 Sign integration, 5 workspace integration and 4 Admin integration tests.
- Sign library and Share workflow WASM checks with locked/offline: passed.
- Signing-service `go vet ./...` and `go test -race -count=1 -timeout=60s ./...`:
  passed. The optional PDF-host binary remains outside this phase's acceptance.
- Rebuilt native `preview_probe`; fresh Linux/Xvfb/lavapipe light, dark and
  640-point narrow runs passed. Each drives a rotated/cropped second page through
  keyboard/pointer placement, review, save/reopen, explicit Resume, fresh review
  and real overlay focus. Every screenshot and finalized accessibility tree was
  inspected. Resolved palette and scale are checked by the probe.

Durable local screenshots, trees, hashes, inspection manifest and check logs:
`~/.local/share/linchpin-evidence/sign-pr200-geist-20261213/`. The first capture
command named a nonexistent fixture and exited before opening a window; corrected
runs use the existing original `two_page` synthetic fixture. Narrow overlay label
clipping remains the previously documented limit; the full recipient name is
present on the focused, editable and selected accessibility node.

These checks do not qualify live provider calls, staff authentication, production
deployment, Windows/macOS or platform screen readers. Earlier phase evidence is
retained; its complete scale matrix is not claimed as rerun here.

## Independent review

GLM 5.3 Flash through OpenCode performed a read-only source review of the
resolved Sign UI/tests, attribution and shared layout/focus behavior. It found no
blocking merge defects. Its one actionable cleanup moved the incoming layout
warning literal into `text::LAYOUT_UNAVAILABLE`, preserving the displayed text.
The reviewer identified existing constrained-layout/Review-tab behavior as product
observations rather than merge defects; this resolution keeps those behaviors.
No tests or native proof were claimed by the review itself.
