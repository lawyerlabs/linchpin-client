# External Plugins: Admin screens

Issue: lawyerlabs/linchpin-ops#71, part 1. Staff plugin pages and `card/v1` results are part 2 and are not in this change.

## What the screens do

The pages are in `services/app/src/router/plugins.rs`, below `/app/admin/plugins`. They are server-rendered and work without JavaScript.
Each route needs an administrator session. Each change also needs exactly one same-origin `Origin` header.
The plugin service decides every change. The app shows its state and sends one request for each action.

- **Installed:** version, digest and one specific status for each package.
- **Available:** uploaded versions that are not installed. There is no Linchpin catalogue yet.
- **Upload:** a manifest of up to 32 KiB. The app changes CRLF to LF, because browsers change the line ends in a text area and that would change the digest.
- **Review:** everything that an approval binds. The approval uses a single-use token for that package, digest and destination.
- **Package:** enable, disable, uninstall, keys and staff access. Uninstall and key deletion need a single-use confirmation.
- **Other integrations:** the rows from spec section 9. The app does not check their status.

If the activation has expired or cannot be verified, the pages offer only disable, uninstall, key deletion and removal of access.

## Service routes

Both routes are read-only and also work without an active module.

- `GET /management/v1/packages/{package}/{digest}` returns the manifest, the state, the configured destination and `approval_current`.
  `approval_current` is false if the saved approval does not match the destination that is configured now.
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
- The spec asks for an activation field and an audit export for administrators. The service has no activation route, and these pages do not have either item.
- The service reports the same state for "never activated" and "receipt not valid". The page says that the receipt is missing, cannot be read or is not valid.

## Tests

`services/app/tests/it/plugins.rs` has one test that runs the pages against the real plugin service in the same process. The other tests use a fake service.
They use synthetic keys and data only. A deployment with real Auth and TLS was not tested.
