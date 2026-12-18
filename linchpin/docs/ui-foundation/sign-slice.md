# First Sign adoption slice

Stage 3 changes presentation only. `SignApp::install` installs the pinned Craft runtime with the real host identity and system appearance reader. The frame requests system mode, contrast and motion and lets retained egui surfaces follow Craft. Native window ownership and renderer remain eframe/wgpu; no redundant AppShell is added.

Recipient entry uses `text::TextField`; ordinary actions use `buttons::Button`; save/reopen errors use `notices::Notice` with the existing persistent live announcements. Existing preparation methods still own every mutation, autosave, immutable review, retry, resume, discard and close decision. `preparation.rs` is unchanged. The exact metadata-only preview message and disabled Send are preserved. No service, upload or provider was exercised.

## Proof

- `cargo test -p linchpin-sign --locked`: 19 passed (5 unit, 14 integration). Two new tests drive the real eframe App by keyboard/AccessKit through recipient creation, explicit resume, failure blocking and retry. Disabled Send is checked on its accessibility node.
- `cargo clippy -p linchpin-sign --all-targets -- -D warnings`: passed.
- `cargo fmt --all --check`, `cargo xtask layers` (22 crates), `git diff --check`: passed. Workspace WASM check is running separately and will be recorded in the final stage report.
- The `native_probe` example hosts the actual app without a special document model. The first-party X11 driver in `investigations/shared-ui/verify_native.py` exercises an isolated Xvfb window, with synthetic PDFs and `XDG_DATA_HOME` outside the user's draft store.
- Final native record: `<scratch>/linchpin-shared-ui/sign-v3/native-run/`. `sign-first-report.json` records real Tab/Enter focus, saved recipient and disabled Send. `sign-report.json` records restart/explicit focused Resume, filesystem save failure, blocked document and window close, retry writing both recipients, Cancel focus for deletion, and explicit delete/close.
- `sign-recipient-saved`, `sign-reopened`, `sign-failed-save`, `sign-retry-saved`, and `sign-closed` have paired PNG and JSON accessibility records. The failed-save screenshot and paired tree were inspected; the open document retained two recipients and Retry save stayed available.

The native driver comes from our existing PDF investigation's first-party X11 driver at `db14e669d`, adapted to isolate roots, capture only the proof window and inspect actual AccessKit disabled state. Its generated inputs are original synthetic content. No external assets are added.

## Review and limits

Reviewed the adoption diff against the model call sites and enabled/focus predicates. Button activation uses Craft's activation result; error notices retain complete messages. Early instrumentation incorrectly used the enclosing egui rectangle's enabled flag, which does not reflect a Craft button's own disabled property. The evidence host now includes `node.is_disabled()`; Send was independently checked in the regression test. One evidence capture preceded framebuffer presentation; the driver now waits for presentation before pairing captures.

This proves Linux synthetic native keyboard and widget-tree behavior, not screen-reader/platform-adapter qualification or complete accessibility. Existing metadata/field controls can overflow at narrow widths; the scoped rail/responsive work is stage 6. #133 ownership locking remains separate and unimplemented here. Native pointer/keyboard evidence does not prove cross-process draft safety, real PDF rendering or provider behavior.
