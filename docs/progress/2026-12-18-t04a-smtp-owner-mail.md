# T04a — real owner mail + firm SMTP (owner-mail module, pilot wiring)

Adds `apps/firm-setup/src/prepare/mail_init.rs`, a pure, network-free module that owns
the firm owner identity, the firm SMTP setting, an owner-only password file and a
confirmation message delivered through an injected `linchpin_sendmail::MailTransport`,
and wires it into the Windows staff pilot and its launcher.

## Implemented (module)

- `owner(email, display_name)`: the owner email is validated by the mail boundary's own
  `recipient()` policy and normalized; the display name is bounded (non-empty, ≤200 bytes,
  no control characters).
- `production_gate(owner, smtp)`: under the crate's `production` feature it refuses a
  synthetic (`.example.invalid`) owner, the fixture display-name default, and a missing or
  incomplete SMTP setting (via `SmtpConfig::validate()`). Pilot and test builds accept
  synthetic input, so their paths keep working.
- `write_password_file(path, password)`: creates the dedicated password file owner-only
  from creation (unix `0600`, before any secret byte is written; on Windows the craft-libs
  `owner_only::create_private_file` call). The file is created new; an existing file holding
  exactly this password is **adopted** (same operator input from an earlier interrupted
  attempt) and one holding anything else **fails closed** as `PasswordFileMismatch`, leaving
  the file untouched and echoing neither value. The setting, journal and logs carry only the path.
- `write_and_confirm(provided)`: the full orchestration — validate owner → validate the SMTP
  setting (`SmtpConfig::validate()`) → `production_gate` → write-or-adopt password file → send
  confirmation — returning the validated `Owner`. Validation and gate failures return
  `MailInitError` before any write, so nothing is created. A password-file write that fails
  after creation (a disk error during `write_all`/`sync_all`) can leave a partial or complete
  residual file: there is no automatic cleanup, a retry adopts the file only when its bytes
  equal the supplied password exactly, and anything else fails closed as
  `PasswordFileMismatch` with the file untouched — recovering from a partial residual file
  means the operator deletes it. A confirmation-delivery failure also returns `MailInitError`
  but preserves the completely written password file, which a retry with the same password
  adopts (a different password fails closed as `PasswordFileMismatch`). The setting is validated **before** the
  password file is written (the review round moved it ahead of `production_gate`), so an
  unusable setting never leaves a secret on disk.
- `send_confirmation(transport, owner)` / `confirm(provided, owner)`: compose the plain-text
  confirmation (LF lines, no `From` header; the sendmail configuration owns the sender) and
  deliver it. `confirm` is the only network-touching piece; it builds the real SMTP transport.
- `MailInitError::recovery()`: a fixed operator-facing phrase per variant (mirrors
  `MailConfigError::reason()`), never quoting the input.

## Pilot wiring (Windows-only)

- `staff_pilot::start` gains `owner_mail: Option<mail_init::Provided>`.
  - `Some(provided)`: at each `StartAuthInit` and `ResumeAuthInit` step the pilot runs
    `write_and_confirm` **before** the Auth container step, then passes `owner.email` /
    `owner.display_name` as `--admin-email` / `--admin-name` instead of the fixture values.
  - `None`: a `production` build returns `PilotError::OwnerMail(OwnerMailInput)` (fail
    closed — never the synthetic admin). A pilot/test build keeps the existing synthetic
    `ADMIN_EMAIL` / `FIXTURE_OWNER_NAME` (`"Synthetic Admin"`) path **byte-for-byte**.
- `PilotError::OwnerMail(MailInitError)` mirrors the `Conflict` variant's `#[cfg(any(windows, test))]` gating.
- Confirmation is **re-sent on the resume path** by design: the admin account does not exist
  until Auth init succeeds, so a duplicate email on resume is accepted. On the resume path
  the password file is adopted (equal) rather than rewritten.

### Interrupted-run idempotency (no journal/resume changes)

Solved inside `mail_init`: earlier phases' `staff_journal` / `resume` are untouched. A crash
between the password-file write and `AuthInstallationId` re-runs the step; the equal password
is adopted and the confirmation is re-sent.

## Input channel

`LINCHPIN_OWNER_MAIL` carries `Provided` as JSON, read once in the launcher's `run_stack`
via `mail_init::provided_from_env()` and passed to `start`. Unset → synthetic path; set but
malformed → the stage fails with a fixed message before any service starts.

`// shortcut: env-var JSON is the interim owner/SMTP input channel; upgrade when Setup grows an interactive prompt`

Exposure window: the JSON (including the SMTP password) is present in the process
environment for the whole Setup run, readable by another process of the same user that can
read the environment. It is never logged or journaled, and the password is only written to
`provided.smtp.password_file`. An interactive prompt should replace the env var and shorten
this window.

## Review-round fixes

- **Secret inheritance:** every child the pilot spawns now calls
  `.env_remove(mail_init::OWNER_MAIL_ENV)` so the SMTP password in `LINCHPIN_OWNER_MAIL` cannot be
  inherited: `wslc::run_wslc_inner`, `staff_pilot`'s attach step, `tailscale_device::request_approval`,
  `tailscale::pull_latest_stable`, and the launcher's two PowerShell spawns. A second review round
  completed the coverage: `prepare::docker::command::capture` (the shared chokepoint for the `docker`
  CLI builder and the cutover `docker_fixture` runner) and `host::run_windows_probe`'s PowerShell
  child; `cutover`'s `backup_fixture` already used `env_clear`. `OWNER_MAIL_ENV`'s doc now states the
  invariant for future spawn sites. Only the `wslc` and `docker::capture` edits are compiled on
  Linux; the `host` probe is `cfg(windows)` in full and, like the remaining sites, is checked
  only by CI.
- **Validation order:** `write_and_confirm` now runs `SmtpConfig::validate()` (mapped to
  `MailInitError::Smtp`) right after `owner()` and before `production_gate`, so the password file is
  never written for an unusable setting — including in non-`production` builds, where
  `production_gate` returns early. A new test (`invalid_smtp_is_refused_before_the_password_file_is_written`)
  proves the failure happens before the file exists.
- **Onboarding text:** the launcher's onboarding header and label are `#[cfg(feature = "production")]`-split.
  A production build says "sign in with the firm owner account you confirmed by email" and drops the
  synthetic-admin wording; a non-`production` build keeps both existing strings byte-for-byte. The
  `production` and `windows-pilot` features are mutually exclusive (`compile_error!` in `lib.rs`), and
  nothing refuses a production build before the UI, so the text is reachable and was corrected. The
  owner is not plumbed into `RunningPilot`; the label names the owner generically.
- **Known scope edge:** a production build that adopts an `Opened::Legacy` journal skips owner-mail
  setup entirely. The legacy path sets `journal = None` (`staff_pilot.rs`), so the
  `StartAuthInit`/`ResumeAuthInit` mail steps never run: no password file, no confirmation, and the
  admin is the legacy account. The `owner_mail.is_none()` guard still fires, but no mail work happens.
  Operator decision: no journal/resume changes this lane; the real-Windows rehearsal **T11** must cover
  this case.
- **Test name:** `write_and_confirm_refuses_a_mismatched_existing_file_without_sending` renamed to
  `write_and_confirm_refuses_a_mismatched_existing_file`; it cannot observe the sending property (no
  transport seam), so the old name overclaimed.

## UNPROVEN / gap

- **No live message was sent.** Only `FakeSink` is used; sending is exercised through the
  injected transport. A real SMTP send (and the craft-libs password-file write) needs
  operator approval and a real relay.
- **`staff_pilot.rs` and the launcher match arms are `cfg(windows)`** and were not compiled
  or type-checked locally (no MSVC linker); they are compiled only by CI
  (`windows-installer.yml`, `release-signing.yml`). Windows-only assumptions:
  - `write_private_new` (Windows) returns `ErrorKind::AlreadyExists` for an existing file —
    verified from the pinned craft-libs source
    (`crates/platform/src/owner_only.rs`), which maps the PowerShell `EXISTS` exit to
    `AlreadyExists` and leaves the file as-is, so adopt-on-equal works there too.
  - The launcher's onboarding text is `#[cfg(feature = "production")]`-split (see Review-round
    fixes); like the rest of the launcher it is not compiled or type-checked locally.
  - `start` now takes 7 arguments; `too_many_arguments` (deny, threshold 7) still passes.
- `clippy --workspace --all-targets` is **red, pre-existing and unrelated**: 11 lints
  (`expect`/`unwrap` under the crate-level `#![deny(clippy::expect_used, …)]`) in
  `services/linchpin-web/sign-module/src/render.rs` and `placement.rs` test code. That crate
  is unmodified here and does not depend on `linchpin-firm-setup` or `linchpin-sendmail`, so
  the failure is independent of this diff. CI selects affected packages, not `--workspace`.

## Checks run (Linux, `scripts/cargo-local.sh`, `--locked`)

- `fmt --all --check` — pass.
- `clippy -p linchpin-firm-setup --all-targets -- -D warnings` — pass (default, `production`, `windows-pilot`).
- `clippy -p linchpin-sendmail --all-targets -- -D warnings` — pass.
- `clippy -p linchpin-auth-server --all-targets -- -D warnings` — pass.
- `test -p linchpin-firm-setup --lib` — pass: **198** default, **200** with `production` (after the
  rebase onto `69fee05`; pre-rebase this lane measured 194/196). Baseline before this lane was
  **186/188**; `mail_init` adds **12** tests (11 original + 1 added in the review round for
  validation-before-write).
- `test -p linchpin-sendmail` — pass: 24 + 11 tests.
- `test -p linchpin-auth-server --lib` — green.
- Dependency graph proven for Windows: `cargo tree --target x86_64-pc-windows-msvc -p linchpin-firm-setup -e normal | grep -c sendmail` = **1** (the SMTP surface is cross-platform; only the sendmail-executable process handling is `cfg(unix)`).

`Cargo.lock` gained one edge (firm-setup → linchpin-sendmail). The Windows
(`x86_64-pc-windows-msvc`) build of this crate was not run locally (no MSVC linker); it is
compiled only by CI.

## CI round fix — Windows trust gate (after first publication)

The first CI run of the published lane (`d79355d`, PR #28) failed at "Run Setup library tests in
production trust mode": `production_gate_refuses_synthetic_and_incomplete_input` expected `Ok(())`
and Windows returned `Err(Smtp(RelativePasswordFile))` — 153 passed, 1 failed, deterministic.

- **Root cause:** the `valid_smtp()` test fixture set `password_file` to the unix literal
  `/run/secrets/smtp`. On Windows `Path::is_absolute()` returns false for a `/…` path (no drive or
  prefix), so `SmtpConfig::validate()` rightly refused it there while Linux accepted it. A
  Windows-only test-fixture bug, not a product-code defect — and not the 1/200 production-mode
  flake disclosed in the PR body, which remains a separate, locally-observed, unreproduced event.
- **Fix:** the fixture now uses the platform-native `std::env::temp_dir().join("smtp-password")`,
  absolute on every platform. `validate()` checks the path shape only; no test reads the file, so
  the fixture path never needs to exist.
- **Evidence gained:** the gate compiled the production build and reached the test step, so every
  `cfg(windows)` surface of this lane (staff_pilot wiring, launcher arms, env-removal sites,
  onboarding split) compiles on Windows. The job's later steps (pilot-trust rejection, artifact
  hash) stay unproven until the amended run passes end to end.
- **Re-verified locally after the fix** (`scripts/cargo-local.sh`, `--locked`): fmt; clippy
  firm-setup default/production/windows-pilot with `-D warnings`; lib tests **198** default /
  **200** production, 0 failed.
