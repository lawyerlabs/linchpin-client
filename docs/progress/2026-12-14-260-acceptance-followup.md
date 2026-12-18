# Issue #260 acceptance follow-up — incomplete

Worktree: `fix/260-acceptance`, based on `3e2025f7c`.

Share's typed file-path input is replaced with the existing workspace `rfd` native chooser. A selected path still reaches `Command::AddFile`; snapshot validation and review/upload safeguards remain in their existing owner. Cancellation dispatches no command. No new dependency version is introduced.

Fresh focused checks in this worktree passed through `scripts/cargo-local.sh`: `cargo test -p linchpin-share --locked` (15 integration tests after the narrow accessible-hash test); `cargo test -p linchpin-sign -p linchpin-admin -p linchpin-workspace --locked -- --test-threads=1` (7 Admin unit + 18 Admin integration, 8 Sign unit + 89 Sign integration, 8 workspace integration; 130 tests total); `cargo clippy -p linchpin-share --all-targets --locked -- -D warnings`; and `cargo fmt --all --check`. Tests and Clippy used the shared `/home/romeshh/.cache/linchpin-apps/target` cache and external `CRAFT_FONTS_DIR=/mnt/sata/linchpin-craft-fonts`. Independent picker review found no issues. Full harness review's isolation and evidence-label findings were fixed and re-reviewed. Final review of the restored wrapping code, narrow accessibility test and whitespace lookup approved with no findings. Final workspace formatting, Share all-target Clippy, Python AST parsing and `git diff --check` passed.

The native acceptance runner uses the current enrolment secret-pipe contract instead of reading the code from stdout. Run 12 passed the synthetic AT-SPI-assisted roundtrip and measured 150% text scaling. Its 390×650/150% review-tail screenshot and paired accessibility tree show the complete wrapped SHA-256 value, expiry and final warning inside the window. Direct AT-SPI focus and chooser activation do not establish keyboard-only navigation. The enlarged-text light/dark test passes for full accessible hash/expiry labels and right bounds, but did not produce failing-before overflow proof.

## Native attempts

Evidence root: `/mnt/seagate/romeshh/tmp/opencode/260-share-acceptance/`.

- Run 1 stopped before GUI startup because the historical fixture omitted `--secret-fd`.
- Run 2 passed pipe-based enrolment and opened device settings, but used an older binary with the typed-path UI.
- Runs 3–5 used binary SHA-256 `98f724e2b086857a6717e8a87d8b14baaa277f9355524673ca98c8ec24962a41`. The native chooser opened, but automation did not complete file selection. No attachment snapshot or roundtrip pass is claimed.
- Run 4's attempted Ctrl+L helper incorrectly supplied keysyms where hardware keycodes were expected. The final attempt removed that helper rather than validating a corrected shortcut; it still failed to select the source. This does not establish a product keyboard defect.

Run 9's screenshots have accompanying AT-SPI trees. Effective 150% text scaling and the synthetic native note/file roundtrip now have measured evidence; constrained review overflow remains under inspection. Existing viewer assets were reused solely to start the local test service; this does not qualify the current viewer.

All service inputs were synthetic and loopback-only. Runtime credentials and evidence remain outside Git. No release, deployment, merge, or issue closure occurred.

- Run 6 reached the focused chooser location entry and entered the path, then failed while focusing Select with an AT-SPI error; it did not establish selection.
- Runs 7–8 exposed stale chooser/focus automation. Run 9 passed the full synthetic native runner: chooser selection led to `File snapshot added.`, note and attachment bytes round-tripped, clipboard link/password and receipt checks passed, and the uncopied-link guard activated. `/mnt/seagate/romeshh/tmp/opencode/260-share-acceptance/run9/scale-bounds.json` measures the review heading at 20 px (1.0) and 30 px (1.5). This is effective 150% rendered text evidence, not yet a clean constrained review visual pass.
- Run 10 used a private 0700 runtime directory without inherited Wayland connections. It passed the synthetic AT-SPI-assisted flow, including chooser cancellation leaving the draft file rows unchanged, and captured the review tail at 390×650/150% without the focused-toggle tooltip. The 150% tail screenshot reveals a real horizontal-overflow defect: the unbroken SHA-256 value widens the review content so expiry and the final warning clip beyond the right edge. App layout repair and rerun are required before constrained review acceptance. The earlier tooltip was visible while focus rested on Expand Options; whether it affects real keyboard users is not established.

- Run 11 stopped at a harness label lookup: the replacement label preserves a newline before SHA-256, while the lookup expected a space. The saved tree contains the full value. The lookup now normalizes whitespace without dropping the filename, size or SHA-256 marker.
- Run 12 passed with the rebuilt wrapping-label implementation. Parent inspected `run12/native-review-390x650-scale-1.5.png` with its `.a11y.txt`: the complete hash wraps, expiry and final warning fit, and no toggle tooltip covers them. `results.json` records assisted roundtrip, chooser cancellation, clipboard, receipt and uncopied-link guard success; `scale-bounds.json` measures 20→30 px. This qualifies this synthetic Linux capture, not every platform or screen-reader behavior.

## Checklist evidence limits

Shared shell adoption is already merged. Current source uses shared identity/footer/centre headers in all three apps. Window titles are consistent; Admin's Unverified states explain their reasons. Share's focused tests cover review/save/recovery safeguards and narrow keyboard routes.

`linchpin/docs/ui-foundation/geist-native-verification.md` and its Sign/Admin captures predate the #260 shell adoptions. They must not be presented as native visual acceptance of the current shell. Share's earlier adoption record likewise explicitly leaves effective native 150% scale and constrained long-review overflow unverified. Its native font was Inter fallback. Current Sign/Admin visual acceptance, rendered cross-app type/spacing comparison, and the Admin setup-task body/navigation duplication need disposition before claiming the whole issue is complete. The app switcher remains outside scope pending owner choice.

## Remaining work

The scoped Share implementation, enlarged-text accessibility test, native capture, final checks and independent review are complete. Packaging and the remaining cross-app acceptance are outstanding. Automated failing-before/passing-after overflow proof was not established: the initial test compared against heading text width rather than the pane, and the later narrow attempt failed label lookup rather than width. Neither is accepted as red overflow evidence. The before/after native captures (runs 10 and 12) are the visual evidence; the new test must not be described as proving that historical overflow. Keyboard-only chooser completion, current Sign/Admin native visual acceptance, cross-app type/spacing and owner visual acceptance are not established by this evidence. Do not close #260 on this checkpoint.
