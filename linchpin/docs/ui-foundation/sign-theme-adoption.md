# Sign theme adoption: correction stage 3

Sign now installs and consumes the verified Unified-based Linchpin theme, existing Craft font definitions and host-egui alignment. Its document title, device-local draft badge, actual save/unsaved state and actions have distinct roles. Hashes, byte counts and storage paths are disclosed under Document details; review diagnostics have their own disclosure.

The presentation tracks a successful write/resume/retry before saying Saved on this device. Opening a PDF with an autosave path alone still says Ready to prepare locally. The preparation model, persistence and close/recovery call paths are unchanged. The exact metadata-only preview message and unavailable Send remain intact.

## Evidence

- Native synthetic lifecycle evidence: `/mnt/sata/linchpin-theme-correction/sign-stage3-final/{light,dark}/native-run/`. Captures pair PNGs with finalized AccessKit JSON for initial/open, saved recipient, reopened draft, failed save, retry and closed document.
- Both runs verify keyboard entry and Add recipient, explicit focused Resume, blocked document/window close after an actual filesystem save failure, retry durably writing both recipients, safe Cancel focus and explicit draft deletion/close.
- The proof host reports egui's `Event::SystemTheme`, which the pinned runtime's installed reader consumes. Its earlier RawInput.system_theme-only override did not reach that path. The current dark evidence records `Some(Dark)` and the actual dark palette; it is an integration-event fixture, not a second live OS-preference experiment.
- The focused regression verifies diagnostics are initially hidden and Saved does not appear until a successful edit writes a draft. Existing preparation and recovery tests pass.

Reference comparison uses the archived Unified prototype and phase 2 native specimen at 1440x1000. Type, ink, surfaces, title and status hierarchy now follow the verified theme. There is deliberately no simulated PDF page. Sign's request/control placement, compact headers and mirrored icon strips are still stage 4 work, not accepted by these captures. Screen-reader/platform-adapter qualification and concurrent locking remain separate.
