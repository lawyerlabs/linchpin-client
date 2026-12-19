# Install prerequisites and reboot-resume verification matrix (T09b)

Plan-only verification matrix for T09b, added at
`deploy/firm/windows/qualify/prerequisites-and-resume.md`. It records no outcome; the run needs a
disposable Windows host this Linux build environment does not have.

## Why a matrix and not code

Traced against `prepare/linchpin-client` @ `61a13cc`, T09b's code surface already satisfies its
acceptance:

- **stock PowerShell 5.1**: the launcher runs `WindowsPowerShell/v1.0/powershell.exe` and pipes
  the embedded `install.ps1` over stdin; CI builds Setup with `shell: powershell` (5.1).
- **Windows/WSL/Tailscale checks**: `install.ps1` gates build/edition, x64 (exit 11), Tailscale
  (exit 8), `wslc.exe` (exit 6), `wslc version` ≥ 2.9.3 (exit 7), a bounded `wslc container list`
  (exit 9) and a probe file (exit 10).
- **denial/cancellation**: UAC-denied provisioner and declined Tailscale approval stay truthful;
  workers are cancellable and recovery is blocking.
- **reboot resume without duplicate state**: reopen starts an Idle gate that revalidates on entry;
  the probe file is deleted; device/stack work resumes from the durable journals and
  `payload::stage` refuses to replace an existing verified file.

The only unmet clause is *"verify on clean Windows without development tools or PowerShell 7"* — a
hardware gate. The one codable-looking delta (pending-reboot → exit 3010) is dead code today:
`install.ps1` neither installs WSL nor requests a reboot, so 3010 is unreachable. That gap is
recorded in the matrix (Matrix E, last row and Matrix F) as a finding to confirm on the host, not
fixed blind.

## Contents

Clean-host requirement, subject-under-test table, evidence rules, and seven matrices: host/OS
gates, Tailscale/WSL/engine gates, denial, cancellation, reboot resume, exit-code→message
truthfulness, and prerequisite-stage accessibility. Cross-references `install.ps1`, `PILOT.md` and
`qualify/README.md`.

## Checks run

Docs-only change. No Rust source changed, so the workspace checks are unaffected.

## Open items

- The matrix has no outcomes until run on clean Windows hardware (T11).
- The 3010 truthfulness gap is to be confirmed (and, if real, fixed) as part of the run.
