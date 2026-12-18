# Sign composition mapping: stage 4

The selected Unified layout supplies matching icon-only native choice strips, contextual pane headers, quiet dividers and compact rails. The production Sign destinations map existing supported state, not the drafting prototype's feature names.

| Region | Destinations / contents | Existing owner |
| --- | --- | --- |
| Start | Request: recipient-name entry and saved names, invitation message, destination note and review. Document information: existing metadata plus truthful page-count/outline limitations. | Sign preparation and existing input buffers; no email/edit/remove or repository integration added. |
| Centre | Document title/local-draft/save state, recovery choices, exact metadata-only warning and expandable diagnostics. | Existing Sign presentation; no simulated page or placement fidelity. |
| End | Add fields: page ordinal and existing Signature/Initials/Date kinds. Fields: existing field list and recipient assignment controls. Adding a field opens Fields so assignment follows creation. | Existing model methods; no geometry, deletion or PDF backend added. |
| Global / footer | Native document picker, protected Close, persistent save error/retry and safe confirmation; Review remains reachable in the Request footer. | Existing preparation/save/recovery policy. |

Both strips directly use pinned Craft Segmented icon entries, with the same named radio-group adaptation qualified in phase 2. Headers use Craft IconButton with stable identities and translated-ready English names/tooltips. Selection and input buffers survive collapse; real focus returns to visible rails. Narrow mode opens one supporting body at a time. Available width and native scale govern layout; prototype pixels are reference measurements only.

No provider call, upload, recent-request service, concurrent locking, imported PDF edit, document-ownership change, AI or package workflow is introduced.

## Verification and visual comparison

Stage 4 evidence is retained outside Git using original synthetic fixtures:

- `<scratch>/linchpin-theme-correction/sign-stage4-final-lifecycle/{light,dark}/native-run/`: 1440x1000 actual Sign captures paired with finalized AccessKit trees. Each appearance passes three preparation checks and six reopen/recovery checks, including actual failed filesystem writes and protected window close.
- `<scratch>/linchpin-theme-correction/sign-stage4-rails-final-proof/{light-1,dark-1,light-2,dark-2}/native-run/`: fourteen checks per ordinary-scale case and twelve per enlarged case. Both columns restore real rail focus, retain pending recipient input/field kind and exclude collapsed content from the tree. Ordinary-scale cases also resize to 640 points and retain input after keyboard expansion.
- Reproduce with `verify_sign.py OUTPUT_ROOT NATIVE_PROBE_BINARY` and `verify_sign_rails.py OUTPUT_ROOT NATIVE_PROBE_BINARY`; both reserve private X display 122 and use isolated synthetic stores.

The 1440x1000 saved-recipient capture was compared with `<scratch>/linchpin-theme-correction/reference-alignment/desktop.png`. Supporting widths, panel surfaces, matching icon strips, restrained dividers, title hierarchy and navy primary action follow Unified. Native checked-radio selection uses fill plus underline rather than implying unsupported tab semantics. The app toolbar remains native Sign chrome. The document centre intentionally has no paper canvas because no PDF rendering exists. Narrow and dark/2x captures were inspected alongside their accessibility records; controls wrap rather than disappearing.

The composition journey regression switches Document information/Request with pending input, creates a recipient, creates an unassigned field, assigns it, edits message/destination, reviews, then verifies a later edit invalidates review. Existing keyboard, autosave, recovery and rail regressions remain enabled. All 25 tests (5 unit and 20 integration), all-target clippy with warnings denied, formatting, layers (22 crates), asset checks and affected Sign-library WASM compilation pass. Full-workspace WASM and platform screen-reader qualification are not claimed.

The preparation model, dependency pins and imported sources have no stage 4 diff. No locking semantics were added. Owner visual acceptance remains a separate review of these artifacts.

Independent review found and resolved field-creation focus loss, wrong-row focus and missing scroll reveal through the egui host. The created field ID now selects the assignment target; one-shot reveal keeps it visible. The two-field keyboard regression checks the new row, and an overflowing-list regression checks visibility. Independent native evidence with 20 fields is at `<scratch>/linchpin-theme-correction/sign-stage4-review-long-list/native-run/`. Arbitrary short-height and platform screen-reader usability are not established.
