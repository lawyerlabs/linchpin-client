# Secure file sharing

Status: Built, not released. Last updated 2026-12-20.

## What a customer can do

- **Share a file with a link.** Use the native app or the command line.
  Add a file, write a note, and review the file names, sizes and digests
  before anything is sent.
- **Choose expiry, read-once or a password.** The sender sets these
  options and reviews them before upload.
- **Keep the file private in transit and at rest on the server.** The
  file and note are encrypted on the sender's device before upload. The
  hosted service never receives the readable file, the decryption key
  or the password. The key travels in the link fragment, which browsers
  do not send to the server.
- **Let the recipient open the share in a browser.** The recipient
  enters the password if one was set. The browser decrypts the file
  locally and checks the digests before showing it.
- **See whether a share was opened.** The sender can list shares and
  see read receipts with the time and the recipient's IP address.
- **Enrol a device with a firm-issued code.** There is no built-in
  server or token. The firm administrator issues a short-lived
  enrolment code.

## Limits

- **Not released.** The work is merged and tested, but no customer
  release is available. Production deployment is not claimed.
- **No agent access.** MCP is deferred. The default build refuses it.
- **Check the link and password separately.** The link and password are
  shown separately. Share the password through a different channel.
- **The server keeps operational records.** It holds expiry times,
  token hashes and recipient IP addresses in its audit log. It does not
  hold readable contents, link keys or passwords.
- **Physical-phone timing and human screen-reader use are not proven.**
  Browser tests used synthetic files on a test workstation.

## Records

- Spec: [share-v1 contract](../../linchpin/contracts/firm-apps/workflows/share-v1.md)
- Progress: [completion audit](../progress/2026-12-14-share-completion-audit.md),
  [browser acceptance](../progress/2026-12-14-share-browser-acceptance.md),
  [MCP deferred](../progress/2026-12-14-share-mcp-deferred.md),
  [published vectors](../progress/2026-12-14-share-published-vectors.md),
  [Windows credentials](../progress/2026-12-14-share-windows-credentials.md)
- Operations: [Share runbook](../operations/share.md)
- Code: [`apps/share`](../../apps/share/README.md),
  [`apps/share-cli`](../../apps/share-cli/README.md),
  [`crates/share-workflow`](../../crates/share-workflow/Cargo.toml),
  [`ee/services/share`](../../ee/services/share/Cargo.toml),
  [recipient viewer](../../ee/services/share/viewer/README.md)

## Next

1. Run the remaining Windows and screen-reader checks.
2. Qualify a production deployment.
3. Ship Share in a named release.
