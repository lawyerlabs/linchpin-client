# Sign phases 1–3 handoff (2026-12-13)

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

Status of the native Sign work for #163, #133 (#135–#137), #164, #119, #108
and #105. Nothing in this handoff is pushed. All branches are local in
`<checkout>/.worktrees/`.

## Branches

| Worktree | Branch | Head | State |
| --- | --- | --- | --- |
| `sign-phase1` | `feat/sign-phase1` | merge `1cc4e4b94` + this doc | Phase 1 integration on `origin/linchpin-apps-dev` `897db340b` (includes the Unified shell, PR #192). |
| `sign-133-ownership` | `feat/sign-133-draft-ownership` | `a887d3d61` | #135–#137 done and verified. Merged into `feat/sign-phase1`. |
| `sign-163-preview` | `feat/sign-163-preview` | `d54a35435` | Preview code verified at `61cfb07b6` and merged into `feat/sign-phase1`. `d54a35435` adds a partial, unreviewed evidence probe that is **not** merged. |
| `sign-164-placement` | `feat/sign-164-placement` | `8d429587b` | Phase 2 step 1 (geometry) done and verified. Based on `a8739a012`; rebase onto Phase 1 before step 2. |

Target directories (build caches) are in `<scratch>/tmp/claude-1000/<name>-target`.

## Phase 1: what is verified

Draft ownership (#135–#137), on `feat/sign-133-draft-ownership`:

- `fmt`, `clippy -p linchpin-sign --all-targets -D warnings`, 28 integration
  tests, the wasm32 library check and `git diff --check` passed.
- A mutation (live region Polite → Off) made the UI test fail, so the
  announcement assertion is real.
- Native evidence for #137: two real processes under Xvfb. Run A: the owner
  exits, the second window is blocked, Try again, Resume. Run B: the owner is
  killed with SIGKILL, then Discard. The owner's draft sha256 did not change
  while the second window was blocked. The `.lock` sidecar remained. The
  screenshots and AccessKit trees were reviewed. They are outside Git in
  `<scratch>/tmp/claude-1000/sign-137-evidence/` (scratch: copy them before
  cleanup if the issue comment needs them).

Preview (#163), on `feat/sign-163-preview` at `61cfb07b6`:

- `fmt`, `clippy`, 8 unit and 43 integration tests passed. No `allow(`,
  `unwrap()`, `expect(` or `panic!` in `src/preview`. The fallback text
  appears once.
- Not yet verified by a reviewer: the wasm32 check (agent report only).

Integration branch `feat/sign-phase1`:

- The `Cargo.lock` conflict was resolved from the base lockfile. It adds the
  same 27 packages as the #163 branch and removes only `windows-sys` 0.59
  (Windows-only; `rustix` 0.38 moves to `windows-sys` 0.52).
- The #163 progress note date and branch name were corrected.
- Gates for Sign, `linchpin-workspace` and Admin were started at handoff
  time. Logs: `<scratch>/tmp/claude-1000/p1-gates/*.log`. Only `fmt` had
  finished (passed). **Treat clippy, tests, wasm and diff-check as not run
  until you read those logs or run them again.**

## Phase 1: what remains

1. Run the gates on `feat/sign-phase1`:
   `cargo fmt --all --check`,
   `cargo clippy -p linchpin-sign -p linchpin-workspace -p linchpin-admin --all-targets --locked -- -D warnings`,
   `cargo test -p linchpin-sign -p linchpin-workspace -p linchpin-admin --locked`,
   `cargo check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked`,
   `git diff --check origin/linchpin-apps-dev HEAD`.
   The `cargo test` summary lines may be hidden by a local shell hook; run the
   `it-*` binary under the target directory from `apps/sign` to see them.
2. #163 native evidence. Write or finish `apps/sign/examples/preview_probe.rs`
   on `feat/sign-phase1` (the partial copy is on `feat/sign-163-preview` at
   `d54a35435`; review it before use). Capture: light, dark, 1×/1.5×/2×
   scale, narrow, keyboard, rotated/cropped page and unreadable PDF, each with
   its accessibility tree. The screenshots must show the Unified shell layout.
   Headless: `xvfb-run` with
   `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json WGPU_BACKEND=vulkan`;
   inject input as egui events (no xdotool). The probe added `"wgpu"` to the
   `egui_kittest` dev-dependency features; keep that only if a test needs it.
3. Replace the merge commits with reviewed commits: dependency pins
   (craft-pdf and patches) separate, then draft ownership, then preview.
4. Owner approval to push, open the PR to `linchpin-apps-dev`, and close
   #133 and #163.

## Phase 2: #164 placement

Step 1 is done: `apps/sign/src/geometry.rs` (page box, rotation, user unit,
percent conversion, clamp, minimum 24×12 pt, tolerance 0.01 pp) with 8 tests.
The rotation inverses were checked by hand.

Remaining steps, after Phase 1 is committed and `feat/sign-164-placement` is
rebased on it:

2. Draft format v2: a `version` field; old drafts open with fields "not
   placed"; a newer version is refused and never overwritten.
3. Placement UI on the shell: use `linchpin_workspace::pane_body` and
   `strip`. Pointer, keyboard and numeric entry; focusable fields with
   recipient names; announcements.
4. Review display.
5. Service JSON mapping (page 1-based, x/y/width/height percent, `%.2f`) and
   a Go stub round trip in the hosted signing adapter. Can run in parallel with 3–4.
6. Native evidence, then a commit at the end of the phase.

Known limit to record: pages with an assumed size.

## Phase 3

- #119: stub only, with the development-only `SIGNING_CALLER_TOKEN` on
  loopback (ADR 0012 decision 8).
- #108 app half: treat a missing or unknown `send_block` as blocked.
- #105: waits for the owner's scope decision.

## Owner decisions still open

- #105 scope and #8.
- Add #163, #164 and #165 to the #117 epic.
- When to push each phase and open its PR.

## Agent setup used

- GLM: `opencode run --model omnirouter/openrouter/z-ai/glm-5.3-flash --auto`.
  It failed three times on router errors (`ECONNRESET`, HTTP 500, "Failed to
  execute statement"); restart on the same model, or move long tasks to
  `pi` with `omnirouter/combo-claude-rotating`.
- Agents need the cargo environment set explicitly: `CARGO_HOME`,
  `RUSTUP_HOME`, `RUSTUP_TOOLCHAIN=stable`, `PATH`, `CARGO_TARGET_DIR`,
  `CARGO_BUILD_JOBS=4`.
- Agents do not commit, push or use `gh`. A reviewer runs the gates and
  commits.
