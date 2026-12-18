# Second consumer proof

Stage 4 uses the same candidate as Sign: canonical Craft installation, host identity, system appearance reader, system mode/contrast/motion, `EguiStyle::Theme`, and direct Craft buttons. The independently buildable PDF frontend remains a process client; the persistent PDFCraft backend retains document identity, edits, validation, history and saves. Imported `apps/pdf` and the original investigation are unchanged.

The PDF host has no egui CentralPanel covering its root, so its `clear_color` must read the themed panel fill. Without that host mapping, eframe's fixed dark clear colour made light-theme text unreadable. Sign's existing panels already cover its root. This consumer-specific host responsibility is not a reason to create a shared shell wrapper.

## Evidence

- `cargo build --manifest-path investigations/shared-ui/pdf-native/Cargo.toml --locked`: passed (dev profile overridden to unoptimized/no debug for this experimental build).
- `cargo clippy --manifest-path investigations/shared-ui/pdf-native/Cargo.toml --all-targets -- -D warnings`: passed. Two inherited proof lint findings were corrected locally: collapse a nested accessibility-node condition, and discard an unused send-error payload instead of returning the large channel error. Neither changes backend semantics.
- `cargo fmt --manifest-path investigations/shared-ui/pdf-native/Cargo.toml --check`: passed.
- Native final run: `<scratch>/linchpin-shared-ui/pdf-final/native-run/`. `pdf-report.json` records navigation through the real persistent backend and retained document ownership; both page captures have paired accessibility JSON. The settled page-two screenshot/tree were inspected: page 2, idle, Previous page enabled and Next page disabled. The visible synthetic BETA page agrees with the tree.
- The frontend/backend native processes and private X server used for this run exited after checking. No provider or upload was used.

## Actual shared and different code

Shared code is upstream Craft's controls, theme resolution, runtime and accessibility machinery. Consumer configuration is a few direct calls selecting existing system policies and matching retained egui surfaces. No common Linchpin-specific theme tokens, workflow, state machine or rail composition has emerged.

Sign owns local recipient/field preparation, autosave, review and failed-save close protection. PDF owns presentation/navigation/cache and dispatches to its persistent backend, with its own dirty/uncertain close policy. Sign uses wgpu; PDF uses glow. Their document lifecycles and host background coverage differ. A shared document or recovery interface would add exceptions without removing real duplication.

This is a native second-consumer theme/control proof, not a complete PDF editor. Add comment's prior timeout, native comment/save/close sequence, backend-death recovery, full document accessibility, arbitrary selection/caret/IME, and combined memory/performance claims remain unqualified. This run did not retry those workflows or rerun the historical 17 backend checks.
