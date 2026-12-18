# Native six-stage Windows setup flow (issue #406)

Implementation fragment. The Windows launcher now presents six ordered stages
instead of one page: (1) Windows and WSLC prerequisites, (2) the published v2
release and companion metadata, (3) an operator-started download and automatic
inspection of every image, (4) the exact saved private staff device and its
authenticated hostname, (5) the exact saved synthetic Auth/Web/Share stack with
the existing health, Serve and no-Funnel checks, and (6) the synthetic
administrator onboarding handoff. Only the current stage's content and actions
are shown.

Flow rules live in a new cross-platform module,
`apps/firm-setup/src/setup_wizard.rs`. It holds no credentials, files or UI; the
launcher owns workers, saved records and container state and records each
worker's verdict there. The rules it enforces:

- Next stays disabled while a worker runs and for any non-pass; it unlocks only
  from a verified pass.
- Entering a stage revalidates it. Entering the release stage invalidates every
  downstream stage, and the launcher clears the prepared images, device, stack
  and onboarding state when it re-verifies a release.
- Prerequisites and the release check run automatically on entry, so re-entry
  and resume revalidate without an extra click. Downloads, device and stack are
  operator-started.
- Recovery is a blocking state, not a seventh stage. Incomplete, conflicting or
  malformed saved state shows recovery guidance and offers no forward override.
- Reading the synthetic code never marks onboarding complete, and Close makes no
  readiness claim.

Back and re-entry are no longer dead ends. Each operator-started stage (download,
device, stack) enables its revalidation action from the required upstream artifacts
rather than from the current artifact's absence, so a stage that already holds a
result can still be revalidated. Starting a revalidation clears the stale downstream
in-memory artifacts before the worker starts — the download clears prepared images,
device, stack and synthetic code; the device clears device, stack and synthetic code;
the stack clears stack and synthetic code — so a failed revalidation cannot leave a
stale artifact behind. The durable journals are untouched, so an exact resume is
unaffected. Back and Next also clear the previous stage's status line, Recovery stays
blocking, and the "Synthetic pilot: use test data only." label is now shown
unconditionally.

The release stage verifies the companion `release-images/<role>.manifest.json` and
`<role>.config.json` metadata as well as `release.json`, so a release whose companion
metadata is missing, altered or mismatched cannot pass and cannot unlock Next.
`wslc::validate_companion_metadata` reuses the same private metadata-reading helper as
`prepare_release` (one protocol, no second parser), so the screen-2 check and the
download-time check cannot drift. The download still re-reads and revalidates the
metadata, so a change made after the screen passes fails closed.

The verified candidate is no longer consumed by the download worker: the
launcher holds `Arc` values and clones a handle into each worker, so a verified
release survives a download and cannot be lost the way the previous
`candidate.take()` path could lose it.

`apps/firm-setup/src/prepare.rs` adds `PilotError { Operation, SavedState }` with
`From<PullError> for PilotError` mapping to `Operation`. `tailscale_device::connect`
and `staff_pilot::start` return it. Both read the saved record as bounded bytes and
decode it as UTF-8, so malformed non-UTF-8 journal bytes map to `SavedState` rather
than `Operation`. When the invocation is resuming a nonempty saved record, failure
of the exact live container inspect — not-found, identity, mount or image mismatch,
or uncertain inspect output — also maps to `SavedState`/Recovery, because a saved
record that does not match the live container cannot be trusted. Initial creation
and later start, status, health and network operations stay `Operation`, so an
ordinary transient failure is not reclassified as corruption.
`RunningPilot::synthetic_code` keeps returning `PullError`.

`deploy/firm/windows/install.ps1` now fails closed on three more gates, each with
its own exit code and without enabling `-Install` or changing enrolment:

- exit 8: Tailscale is not installed in Program Files.
- exit 9: the WSL container engine did not answer a bounded query
  (`wslc container list`, 15 second limit) or reported an error. Standard output
  and error are drained asynchronously, so normal container-list output is not
  mistaken for a full-buffer timeout.
- exit 10: Setup could not create, read and delete a probe file under
  `%LocalAppData%\LinchpinWindowsPilot`. The script prints the probe location and
  that it is deleted before Setup finishes.

The Windows 11 Pro/Enterprise x64 checks and the WSLC version gate (2.9.3) are
unchanged, as is the `-Install` refusal.

## Accessibility

The stage heading is a focusable non-interactive label, and egui focus moves to
it with `request_focus` whenever the stage changes. Back, Next, Close and every
stage action are ordinary buttons, operable by keyboard, disabled while a worker
runs. The status line is a polite live region. Colours and fonts come from
`LinchpinTheme`.

Two SHOULD departures, consistent with the previous launcher and `main.rs`:
user-facing text is raw English rather than a Craft translation pack (this
workspace has no translation resolver wired for the launcher), and the content
relies on the outer `ScrollArea` for keyboard scrolling rather than the explicit
scroll buttons `status_ui` draws.

## Checks run

- `scripts/cargo-local.sh fmt --all -- --check`
- `scripts/cargo-local.sh test -p linchpin-firm-setup --locked` (Linux)
- `scripts/cargo-local.sh test -p linchpin-firm-setup --locked --features
  windows-pilot` (Linux)
- `scripts/cargo-local.sh clippy -p linchpin-firm-setup --all-targets --locked --
  -D warnings` (Linux)
- PowerShell AST parsing of `deploy/firm/windows/install.ps1`
- `git diff --check`

The final independent wizard review returned APPROVE with no blocking finding.
The wizard unit tests cover gating, release invalidation, back revalidation,
navigation refusal while a worker runs, and the last-stage boundary. These are
Linux checks only.

## Not performed (no claim)

No Windows runtime proof exists for this change. The following are explicitly
unperformed and unclaimed:

- No Windows build, type-check or run of the launcher; the six-stage window,
  focus move, live region and button states are unverified on Windows. Linux
  checks do not compile the `#[cfg(windows)]` launcher or PowerShell worker.
- No UI Automation tree read, Narrator pass, visual check or zoom check. Nothing
  here qualifies Windows accessibility.
- No execution of the new install.ps1 gates. `wslc container list` as the bounded
  engine query is unqualified: if the subcommand name differs on the target WSL
  build, the gate fails closed rather than passing.
- No WSLC, container, reparse-point, Tailscale device or staff-stack execution.
- No proof of operational readiness, production enrolment or release; the
  synthetic pilot remains a pilot.
