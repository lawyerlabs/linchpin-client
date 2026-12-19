# Prerequisites and reboot-resume verification matrix (T09b)

**Plan only, not a qualification run.** This document records no outcome. It defines how to
verify T09b on a clean Windows host; the run itself needs disposable Windows hardware this
repository's Linux build environment does not have. A row is evidence only once an operator has
run it on the host, with the revision and Setup hash recorded; until then every row is *not done*.

## What this verifies, and what it does not

T09b acceptance: *stock PowerShell 5.1 runtime, supported Windows/WSL/Tailscale checks, and
denial/cancellation/reboot resume without duplicate state, on clean Windows without development
tools or PowerShell 7.*

It covers the launcher's **Prerequisites** stage (the embedded `install.ps1`) and the flow's
**resume** behaviour. It does **not** cover install, update, rollback, repair or uninstall — those
are T08b/T09c/T11. The results feed Checkpoint B and T11's exact-artifact qualification.

## Subject under test

| Item | Value to record |
| --- | --- |
| Setup executable | `LinchpinSetup.exe` from `build-launcher.ps1` (record its SHA-256) |
| Prerequisite script | `deploy/firm/windows/install.ps1`, embedded in the launcher (`include_str!`) |
| Launcher runner | `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe`, `-NoLogo -NoProfile -NonInteractive -EncodedCommand`; the script arrives on stdin |
| Release revision | the shown `release.json` id/revision (synthetic RC) |
| Commit | the repository commit the artifact was built from |

The launcher never passes `-Install`; that switch still throws "Firm installation through WSL
containers is unavailable in this build" and is out of scope here. Firm install runs through the
launcher's later stages, not this script.

## Clean-host requirement

Use a disposable **Windows 11 Pro or Enterprise x64** host with:

- **no development tools** — no Rust, no cargo, no Git, no Visual Studio;
- **no PowerShell 7** — `pwsh.exe` absent; only Windows PowerShell 5.1 present. Record
  `$PSVersionTable` and the `powershell.exe` path;
- a local standard user **and** a local administrator (for the WSL-install step and UAC);
- a synthetic tailnet approved for testing, and synthetic images only.

Record Windows build, edition, architecture, PowerShell version and test date before starting.
Keep client data, real credentials, device-approval links and sign-in codes out of all evidence.

## Evidence per row

For every row record: expected vs observed, **pass / fail / blocked**, the observed exit code or
message, and (where visual) a screenshot **paired with its accessibility tree**. Automated
accessibility output alone is not a human screen-reader pass. A blocked or unsupported row is not a
pass. Redact secrets. Do not modify a shared or production deployment.

## Matrix A — host and operating-system gates

`install.ps1` requires `CurrentBuildNumber >= 22000` and `EditionID` in {`Professional`,
`Enterprise`}. A failure throws to stderr and exits 1, which the launcher maps to its generic
status ("Prerequisite setup stopped. See the details below."); the thrown text appears in the
output log. No scenario here offers a forward override.

| Scenario and steps | Acceptance observation |
| --- | --- |
| Supported host: Windows 11 Pro or Enterprise, x64 | Prerequisites reach exit 0 ("Windows prerequisites are satisfied. Firm installation is pending.") and Next unlocks the Approved release stage. |
| Windows 10 or Windows 11 Home | Exit 1: generic status line, with "This preview requires Windows 11 Pro or Enterprise." in the output log. Gate is Failed; no advance. |
| Non-x64 (ARM64) host | Exit 11 → "This installer currently supports x64 Windows." No advance. |
| Native `Program Files` unresolvable (unusual 32-bit/WOW environment) | Exit 1: generic status, with "Native Program Files could not be located." in the output log. No advance. |
| 32-bit PowerShell host | The `Is64BitProcess`/`ProgramW6432` fallback still resolves native Program Files before the gates proceed (record which branch was taken). |

## Matrix B — Tailscale, WSL CLI and engine gates

| Scenario and steps | Acceptance observation |
| --- | --- |
| Tailscale not installed (`%ProgramFiles%\Tailscale\tailscale.exe` absent) | Exit 8 → install-Tailscale message. No advance; the download and sign-in buttons are present. |
| Tailscale installed but not signed in | The script cannot see sign-in; the gate passes presence and the flow relies on the later device stage. Record the observed behaviour (expected: presence passes; sign-in is a later-stage concern). |
| `wslc.exe` absent (`%ProgramFiles%\WSL\wslc.exe`) | Exit 6 → "Install WSL in an administrator terminal with wsl --install --no-distribution…". |
| `wslc` present, version below 2.9.3 | Exit 7 → "Update WSL with wsl --update, then reopen Setup." |
| `wslc version` output unparseable / non-zero exit | Exit 1: generic status, with "Could not read the WSL container CLI version." in the output log. |
| Engine does not answer `wslc container list` within 15 s (WSL busy/stopped) | Exit 9 → engine-did-not-answer message. |
| Engine answers `container list` with a non-zero exit | Exit 9 → engine-reported-an-error message. |
| Probe path unwritable (read-only or ACL-denied `%LocalAppData%\LinchpinWindowsPilot`) | Exit 10 → probe message naming the folder. No partial probe file left behind. |
| All gates satisfied | Exit 0; the probe file is created, read back, and **deleted** before Setup finishes. Confirm `%LocalAppData%\LinchpinWindowsPilot` holds no `setup-probe-*.tmp`. |

## Matrix C — denial

| Scenario and steps | Acceptance observation |
| --- | --- |
| Decline the Tailscale approval (close the tab without approving) during the device stage | The device stage stays failed/recovery, no device record is created, and Setup does not claim the device connected. |
| Different Windows account than the one used before a WSL change | Setup reports the mismatch state truthfully rather than a stale pass. |
| Deny an elevation prompt if one is offered | Setup reports the real state (no false success). The protected-store provisioner's UAC handling is qualified separately (#341). |

## Matrix D — cancellation

| Scenario and steps | Acceptance observation |
| --- | --- |
| Close Setup while a prerequisite check is running | Reopening reaches an Idle prerequisite gate that must be re-run; no worker verdict is preserved; no partial probe file remains. |
| Close Setup between stages | Reopening re-runs Prerequisites/Release; nothing finds a stale pass. |
| Cancel/close during the download, device or stack worker | The stale in-memory artifact is cleared; the durable journal is untouched, so an exact resume is unaffected and no duplicate artifact appears. |

## Matrix E — reboot resume without duplicate state

Follow PILOT.md step 1 (and step 5) on the same synthetic deployment; record the release revision.

| Scenario and steps | Acceptance observation |
| --- | --- |
| WSL not yet installed: run step 1 (exit 6), then `wsl --install --no-distribution` as admin; if Windows asks to restart, reboot; reopen Setup as the **same** account; recheck prerequisites | Prerequisites auto-run on entry and reach exit 0. `%LocalAppData%\LinchpinWindowsPilot` holds no leftover probe; no other state was created by the aborted first attempt. |
| Restart Windows after the stack is prepared (PILOT step 5); reopen Setup; recheck release; reconnect | Setup reuses the **identical** staff device (same hostname) and the same prepared service state; it does **not** create a second device, named volume, helper container or journal. |
| Reboot a second time and repeat | Resume is stable and idempotent: still the same device/state, still no duplicates. |
| Reopen Setup against a **different** release revision than the saved one | Setup refuses to resume against the different release (recovery guidance), rather than reusing the old state. |
| Pending-reboot case: force a pending reboot for any reason, then run prerequisites | **Record the observed exit.** Expected truthfulness gap to confirm: `prerequisite_outcome` maps exit **3010** → "Restart Windows and open Linchpin Setup again as the same user", but `install.ps1` never emits 3010, so a genuinely pending reboot surfaces as exit 9 ("restart WSL"). If observed, log this as a **finding**, not a pass. |

## Matrix F — exit-code to message truthfulness

For each code observe the exact status line and that no forward override appears.

| Exit | Expected status | Advance? |
| --- | --- | --- |
| 0 | "Windows prerequisites are satisfied. Firm installation is pending." | Next unlocks |
| 1 (generic/throw) | the thrown message, or "Prerequisite setup stopped. See the details below." | no |
| 3010 | "Restart Windows and open Linchpin Setup again as the same user." | no |
| 5 | "Close this window and reopen Linchpin Setup without administrator privileges." | no |
| 6 | install-WSL-in-an-admin-terminal message | no |
| 7 | "Update WSL with wsl --update, then reopen Setup." | no |
| 8 | install-Tailscale message | no |
| 9 | "The WSL container engine did not answer. Restart WSL, then check again." | no |
| 10 | probe-folder message | no |
| 11 | "This installer currently supports x64 Windows." | no |
| other | "Prerequisite setup stopped. See the details below." | no |

## Matrix G — accessibility of the Prerequisites stage

Per the repository's UI rules: keyboard-operable with no trap, real focus movement
(`request_focus`), accessible role/name/state, a polite live region for the status line, and
contrast ≥ 4.5:1 for text and ≥ 3:1 for controls, with colour not the only signal.

| Scenario and steps | Acceptance observation |
| --- | --- |
| Keyboard alone: Tab through the heading, the three external-link buttons, the check button, Back/Next/Close | Visible focus, logical order, no trap; every control operable; heading receives focus when the stage is entered. |
| Human screen reader (e.g. Narrator) on the stage | Heading, stage detail, the "Synthetic pilot: use test data only." label, each button name and the status change are announced; the status is a polite live region. Record the transcript. |
| Forced fail (e.g. remove Tailscale) and re-read | The failure status is announced; no colour-only signal carries the state. |
| 200% Windows text / zoom in a narrow window | All controls and the status remain reachable and readable; no essential action is clipped. |

## Not performed / no claim

- No Windows host was accessed to produce this document; no row has an outcome.
- No build, run, type-check or accessibility read of the launcher on Windows; nothing here
  qualifies Windows accessibility.
- No WSL, Tailscale, container or staff-stack execution.
- No proof of operational readiness, production enrolment or release; the synthetic pilot remains a
  pilot. A blocked or unsupported row is not a pass.

## Cross-references

- [`../install.ps1`](../install.ps1) — the embedded prerequisite script.
- [`../PILOT.md`](../PILOT.md) — the operator pilot steps this matrix follows.
- [`README.md`](README.md) — the credential-store harness, including the manual restart check
  reused for the device/store resume rows.
- [`../../../../docs/progress/2026-12-17-firm-setup-native-six-stage.md`](../../../../docs/progress/2026-12-17-firm-setup-native-six-stage.md)
  — the flow that already fails closed on the same gates.
