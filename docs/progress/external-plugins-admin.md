# External Plugins: Admin screens

Issue: lawyerlabs/linchpin-ops#71, part 1. Staff plugin pages and results are in [external-plugins-staff.md](external-plugins-staff.md).

## What the screens do

The pages are in `services/app/src/router/plugins.rs`, below `/app/admin/plugins`. They are server-rendered and work without JavaScript.
Each route needs an administrator session. Each change also needs exactly one same-origin `Origin` header.
The plugin service decides every change. The app shows its state and sends one request for each change.

- **Installed:** version and one specific status for each package. The digest is on the page of the package, under "Technical details". The activation code form activates or renews the module. Get the current receipt recovers a lost answer without adding time.
- **Available:** uploaded versions that are not installed. There is no Linchpin catalogue yet.
- **Upload:** a manifest of up to 32 KiB. The app changes CRLF to LF, because browsers change the line ends in a text area and that would change the digest.
- **Review:** everything that an approval binds, the keys and the staff access, in [one form](2026-12-28-plugin-install-one-form.md). The approval uses a single-use token for that package, digest and destination.
- **Package:** enable, disable, uninstall, keys and staff access. Uninstall and key deletion need a single-use confirmation.
- **Audit list:** a JSON download of the latest 500 events. It also works without an active module.
- **Other integrations:** the rows from spec section 9. The app does not check their status.

If the activation has expired or cannot be verified, the pages offer only disable, uninstall, key deletion and removal of access.

## Service routes

Both routes are read-only and also work without an active module.

- `GET /management/v1/packages/{package}/{digest}` returns the manifest, the state, the configured destination, `approval_current` and `uninstall_pending`.
  `approval_current` is false if the saved approval does not match the destination that is configured now.
  `uninstall_pending` is true if an uninstall started and did not finish. The page then offers only a repeated uninstall.
- `GET /management/v1/packages/{package}/access` returns the staff IDs that have access.

## Configuration

The section is optional. Without it, the pages say that External Plugins is not configured.

```json
"plugins": {
  "origin": "http://127.0.0.1:8097",
  "credential_file": "/etc/linchpin/linchpin-app-plugins-credential.hex"
}
```

`origin` must be a loopback IP address and port. The port above is an example.

## Limits

- The service cannot run container plugins yet. The review shows a container package but does not offer approval.
- An uninstalled version keeps its approval. An administrator can enable it again without a new approval. Its keys and staff access are deleted.
- Activation and renewal need licence delivery configuration and a reachable plugin service. Both forms stay available while active, expired or unavailable. See [external-plugins-activation.md](external-plugins-activation.md).
- A missing receipt is Not activated. An expired receipt is Expired. An unreadable or invalid receipt is Unavailable.

## Tests

`services/app/tests/it/plugins.rs` has one test that runs the pages against the real plugin service in the same process. The other tests use a fake service.
They use synthetic keys and data only. A deployment with real Auth and TLS was not tested.
