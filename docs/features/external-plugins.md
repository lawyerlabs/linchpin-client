# External Plugins

Status: Built, not released. Last updated 2026-12-28.

## What a customer can do

- **Add an approved service to the staff workspace.** CanLII lookup is the
  first plugin.
- **Stay in control.** An administrator reviews and approves the exact version,
  gives staff access, saves the service key, and can disable the plugin.
- **Revoke an approval.** An administrator can revoke the approval of one exact
  version. A revoked version cannot be enabled until it is approved again;
  if it is in use it is disabled at once. Keys and staff access are kept, and
  the revocation is recorded in the audit list.
- **Install in one form.** The review page has the approval, the keys and the
  staff access. One button does the full install.
- **See what is sent.** A plugin that changes something sends it only after the
  staff member confirms the values.

## Limits

- **Needs activation.** It needs a licence and values from Linchpin. See
  [the guided setup](../../deploy/compose/DESKTOP.md#use-external-plugins-and-draft).
- **CanLII needs a service key.** The guided setup includes its backend; an
  administrator must activate the plugin and provide the firm's CanLII key.
- **Not proven live.** Tests used synthetic keys and a stand-in for CanLII.
  There was no live CanLII call, and no test got a catalogue from a real server.

## Records

- ADR: [0007 Firm plugin host](../adr/linchpin/0007-firm-plugin-host.md),
  [0019 Per-module licences](../adr/linchpin/0019-per-module-entitlements.md)
- Progress: [full synthetic run](../progress/external-plugins-full-run.md),
  [signed catalogue](../progress/2026-12-23-plugin-catalogue.md),
  [guided setup](../progress/2026-12-24-guided-setup-plugins-draft.md),
  [install in one form](../progress/2026-12-28-plugin-install-one-form.md),
  [revoke an approval](../progress/2026-12-29-revoke-plugin-approval.md)
- Operations: [plugin key copies](../operations/plugin-key-copies.md)
- Code: [plugin routes](../../services/app/src/router/plugins.rs),
  [`ee/services/plugins`](../../ee/services/plugins/Cargo.toml)

## Next

1. Run CanLII with a real key, after approval.
2. Ship External Plugins in a named release.
