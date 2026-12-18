# 2026-12-13 — Sign local draft ownership: implemented + native evidence

## What is implemented (#135–#137, `apps/sign/src/ui.rs` + `local_draft_path`)

- Opening a PDF acquires the local draft lock before any draft is used. A saved draft pauses editing at an explicit Resume/Discard choice.
- A failed lock acquisition blocks the document: visible message (`"This draft is open in another LinchpinSign window."`), focused Try again button, announced via a `live=polite` AccessKit node.
- No polling, no takeover, no stale-lock deletion. Retry is explicit (Try again), and recovery after the owner exits — normally or by crash — leads to the explicit Resume/Discard choice, never auto-resume. Discard deletes the draft JSON but never the `.lock` sidecar.
- Local-machine only: same-device window ownership; nothing about hosted or cross-device custody.

## Evidence (issue #137) — two real native processes under Xvfb

- Example `apps/sign/examples/draft_ownership_probe.rs` scripts the roles (owner / blocked-resume / blocked-discard) with keyboard injected as egui events. The orchestration script, screenshots and AccessKit trees stay outside Git.
- Run A: P1 opens the synthetic PDF, saves a draft, exits normally; P2 is blocked, presses Try again, gets the explicit Resume/Discard choice, chooses Resume (editor reopens, recipients=1).
- Run B: same but P1 is killed with SIGKILL; P2 is blocked, presses Try again, chooses Discard (`Local draft deleted.`, recipients=0).
- All screenshots non-blank (1600×1000, lavapipe software Vulkan); AccessKit tree JSONs captured at blocked, choice and post-choice states.
- Owner's draft sha256 unchanged while P2 blocked in both runs (`f860fc64…`); `.lock` sidecars present after everything in both runs.
- `linchpin/docs/project-summary.md` does not exist on this branch, so this fragment records the change.
