# Windows launcher PowerShell 5.1 compatibility — partial qualification

The launcher now supplies static CRT rustflags through Cargo's target-specific environment variable instead of a quoted `--config` JSON argument. It restores any caller-provided value before exit. This avoids Windows PowerShell 5.1's legacy native-argument quoting without changing the Cargo build features or output.

A local PowerShell 7.7 harness forced legacy native-argument passing and used a mock Cargo to verify the exact build arguments, `windows-pilot` feature, static CRT rustflags and caller-environment restoration. The diff and workflow YAML checks passed. Independent review found the environment-restoration issue; the fix was re-reviewed and approved.

Actual Windows PowerShell 5.1, MSVC compilation and launcher execution remain unverified locally. The follow-up CI-only change selects the stock `powershell` shell so the existing hosted Windows package job exercises this path; hosted packaging is not clean-Windows runtime qualification.
