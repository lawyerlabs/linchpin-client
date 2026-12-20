# Secure file sharing

Status: Built, not released. Last updated 2026-12-20.

## What a customer can do

- **Share a file with a link.** Staff connect through the firm's
  Tailscale network, then sign in to Share in the browser.
- **Keep the file private in transit and at rest on the server.** The
  file and note are encrypted on the sender's device before upload. The
  hosted service never receives the readable file, the decryption key
  or the password. The key travels in the link fragment, which browsers
  do not send to the server.
- **Let the recipient open the share without Tailscale.** The recipient
  uses a separate browser link and enters the password if one was set.
  The browser decrypts the file locally and checks its digests. The link
  does not grant access to the staff workspace.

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
  [published vectors](../progress/2026-12-14-share-published-vectors.md)
- Operations: [Share runbook](../operations/share.md)
- Code: [staff web routes](../../services/linchpin-web/src/router.rs),
  [`crates/share-workflow`](../../crates/share-workflow/Cargo.toml),
  [`ee/services/share`](../../ee/services/share/Cargo.toml),
  [recipient viewer](../../ee/services/share/viewer/README.md)

## Next

1. Finish physical-phone and human screen-reader checks.
2. Qualify a production deployment.
3. Ship Share in a named release.
