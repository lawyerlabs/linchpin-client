# Combined Sign and Share base

Created `linchpin-apps-dev` from the completed Share extraction. Restored Sign,
its Go signing-service prototype, theme licence/provenance and relevant design
records from monorepo `dev` at `f01177f25`. The root Cargo workspace contains only
Sign, Share core and Share service, with inherited versions/features and applicable
patches; unrelated unused patch entries are omitted.

No product source, existing test or fixture is changed. The preview spike remains
in its agent's worktree; the combined branch preserves its expected Sign path and
records the checkpoint/rebase/check procedure without performing it.

Monorepo `dev` and the Share-only checkpoint branch remain unchanged. This branch
retains private history and has not been published. Validation does not establish
native UI acceptance, provider integration or production readiness.
