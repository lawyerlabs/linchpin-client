# Signed plugin catalogue

Issue: lawyerlabs/linchpin-ops#75. Contract: [plugin-catalogue-v1.md](../../linchpin/contracts/firm-apps/plugin-catalogue-v1.md).

## What the app does

- Admin, External Plugins, Available shows the signed Linchpin catalogue above the uploaded versions.
- The app checks the signature before it reads the index. It refuses the full index if one check fails.
- "Review and install" sends the exact manifest from the index to the plugin service as an upload. It does not approve or enable a version.
- The review page shows if the exact version is in the signed catalogue.
- If the catalogue is not reachable or is not valid, the page says so. Installed plugins and private uploads continue to work.
- Only the Available page, the review page and "Review and install" read the catalogue. The request has no credential and no firm data.
- The app keeps a good index for 5 minutes. After a failure, it waits 30 seconds before it tries again.
- The app refuses a revision that is lower than one it accepted since its last start.

## Configuration

The `catalogue` block in the `plugins` section is optional. The app has no built-in key.

```json
"plugins": {
  "origin": "http://127.0.0.1:8097",
  "credential_file": "/etc/linchpin/linchpin-app-plugins-credential.hex",
  "catalogue": {
    "url": "https://<licensing host>/v1/plugins/catalogue",
    "keys": { "<key_id>": "<base64 of the 32-byte Ed25519 public key>" }
  }
}
```

The app does not start if the URL is not a plain `https://` URL, or if a key is not valid.

## Not done

- There is no production signing key. The operator must approve its creation and use.
- No catalogue is published.
- The tests use a synthetic key and no network. No test got a catalogue from a real server.
