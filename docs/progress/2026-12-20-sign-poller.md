# Sign background poller (PR 5)

- `sign_poller::poll_once`: OutcomeUnknown status read; InProgress recipients_extended,
  next-signer invitations, closure notices; Completed artifact download, SHA-256
  verification, raw filing, completed copies.
- `FirmForward`: `recipients_extended`, `artifact`; `FirmError`: Throttled, NotAccepted,
  NotYourTurn. `DraftStore`: `active_submissions`, `advance_to_*`, `close_submission`,
  `mark_filed` (new `Filed` status).
- PR 4 not yet on a remote branch: `send_completed_copy`, `send_owner_notice`,
  `OwnerNoticeEvent` are stubs in `sign_mail.rs` (marked `// stub: PR4 owns this`).
- shortcut: meta.bin is unencrypted JSON; PR6 encrypts with draft key.

Checks: `cargo test -p linchpin-app` 182 passed; clippy `-D warnings` clean;
`cargo fmt --all --check` clean.
