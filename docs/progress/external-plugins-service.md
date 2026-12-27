# Private External Plugins service

The service handles existing HTTPS backends and persists raw manifests,
exact approvals, installation state, access grants, and redacted audit
events in SQLite. Container lifecycle belongs to the host runner. On each
staff call, delegated Auth admission comes first, followed by the LM1
module receipt, readiness and exact approval, staff access, wire inputs,
and single-use confirmation for a write. The service checks the live
receipt and the same installation and grant generation before disclosure.
The plugin list and the plugin details get the same second check: sign-in,
receipt, approval, access and version. The list then leaves out a plugin that
changed. An action checks access before it reports an unusable request body.

## Run a test instance

Build with `scripts/cargo-local.sh build --locked -p linchpin-plugins-service`.
Pass the binary a JSON configuration file with these fields.

| Field | Value |
|---|---|
| `listen` | Literal loopback address and port, for example `127.0.0.1:8784` |
| `database` | SQLite filename in a private service directory |
| `auth_origin`, `auth_ca_file` | Existing Auth HTTPS origin and optional private CA file |
| `auth_installation_id`, `product_installation_id` | Bound Auth and product installation IDs |
| `management_credential_file`, `staff_credential_file` | Separate files for the two Auth service credentials |
| `deployment_id`, `receipt_file`, `receipt_keys` | LM1 deployment ID, receipt file, and a key-ID to unpadded base64url public-key map |
| `backends` | Package-ID to object map. Each object has the exact HTTPS `destination` and a dedicated `credential_file` |
| `canlii_key_mount` | Optional folder for the projected `firm.canlii`/`api_key` file, mounted read-only at `/run/plugin-keys` with `CANLII_API_KEY_FILE=/run/plugin-keys/canlii`. The copy is plain text, so the folder must be in memory (tmpfs) |
| `key_mounts` | Optional map of package ID to folder, for each other backend that needs its key, for example `{"firm.legalx": "/instance/legalx-key"}`. The service writes the `api_key` of that package to the file `api_key` in the folder. The same rules apply as for `canlii_key_mount`. The package must be in `backends` |
| `vault_key_file` | Optional file with the key that encrypts saved plugin keys. The default is `plugin-vault.key` beside the database. The service makes it on the first start |

For CanLII, set the destination to the complete HTTPS URL ending in
`/v2/action`. The service checks `GET /healthz` on the same HTTPS origin
with the same dedicated bearer, and expects 204. Dispatch sends only the
valid wire v2 action JSON and the backend bearer. The CanLII API key belongs
in the separate backend mount. Keep the database, receipt and all bearer
files in protected deployment state. Only one service process can use a
database folder or a key folder; a second process stops at
startup. The same is true for the folder of `vault_key_file`. The locks are the empty files
`plugin-keys/service.lock`, beside the database, and `service.lock` in the
key folders and in the folder of the vault key. The database path must
not be a link.

**Saved plugin keys are encrypted** (AES-256-GCM) with the key in `vault_key_file`. That file must not be in `plugin-keys/` or in a key folder; the service refuses to start if it is. At startup, the service removes a saved key that is plain text, and the administrator saves it again. Old copies can stay in backups or in free disk space.

- Keep a separate copy of `vault_key_file`, for example in a password manager. Do not put it in the same backup as `plugin-keys/`.
- If the file is lost, the service makes a new one, and each saved key shows as `missing`. The administrator saves the plugin keys again.
- If the file is damaged or its mode is wider than 0600, the service does not start.
- The encryption does not protect against a person who has the full disk, or root on the running server.

Key routes (management only): `PUT /management/v1/packages/{id}/keys/{secret}` sets a key, `DELETE` removes it, and `GET /management/v1/packages/{id}/keys` reports `configured`, `missing`, or `incomplete`. `incomplete` means a set, delete, or uninstall change did not finish; staff calls return `503 setup_required` until an administrator repeats the change. For an unfinished set or delete, set or delete that key again, or uninstall. For an unfinished uninstall, uninstall again. A required key that is missing makes staff calls return `503 setup_required`. The CanLII key is also projected to `canlii_key_mount` when configured. Mount the `canlii_key_mount` folder read-only at `/run/plugin-keys` and set `CANLII_API_KEY_FILE=/run/plugin-keys/canlii`; the folder must be separate from service state, and the service refuses a mount that overlaps the vault or database folder. For `key_mounts`, mount the folder of a package read-only in the container of that package only. Two packages cannot share a folder, and a folder cannot be inside another one. A version switch is refused (409) while an undeclared key is saved.

Operator rule for CanLII: the container user ID must equal the owner of the key file. Start the CanLII container with the plugin service's user ID (`--user <uid>:<gid>`); the image default user 10001 cannot read the owner-only key file when the service runs with a different user ID and gets `setup_required` while a key is set. Mount the backend token in a separate directory from the key mount.

`PUT /management/v1/receipt` takes `{"receipt":"…"}`. It checks management
admission before it validates or installs the receipt. It also works before activation
and after expiry. The service verifies LM1 against its configured deployment and
keys, refuses older revisions, and replaces the owner-only file atomically.
The folder of `receipt_file` must be writable by the service.
See [activation and recovery](external-plugins-activation.md).

The management routes use Auth's `linchpin:plugins:management` audience.
`POST /management/v1/packages` takes a raw manifest and returns the package
ID and digest. Submit the approval to
`PUT /management/v1/packages/{id}/{digest}/approval`, enable that exact digest
with `POST /management/v1/packages/{id}/{digest}/enable`, and grant or revoke
staff access through `PUT /management/v1/packages/{id}/access/{staff}` with
`{"allow": true}` or `{"allow": false}`. Post to
`/management/v1/packages/{id}/disable` or `/management/v1/packages/{id}/uninstall`
to stop the install. Inspect state at `GET /management/v1/packages` and the
most recent audit entries at `GET /management/v1/audit`.

The staff routes use Auth's `linchpin:plugins:staff` audience. Both plugin
audiences are browser-session only. The trusted broker exchanges a staff
session for a delegated token; the browser and backend never receive that
token. The private service routes take no agent ID supplied by a caller.
There is no autonomous agent route in this slice.
List or view permitted plugins at `GET /staff/v1/plugins` and
`GET /staff/v1/plugins/{id}`. The list has the package ID, label and declared `apps` of each plugin. Post the exact wire v2 action to
`/staff/v1/plugins/{id}/actions/{action}`, with the `revision` from the
plugin view in the `Linchpin-Plugin-Revision` header. For an explicitly confirmed
write, post the same JSON to that action's `/confirm` route first, then
include the returned token in the `Linchpin-Plugin-Confirmation` header for
one dispatch. Do not automatically retry a write with an unknown outcome.

Test with `scripts/cargo-local.sh test --locked -p linchpin-plugins-service`.
The integration test uses the frozen approval fixtures and an injected
synthetic backend. Browser and key-management wiring, container lifecycle,
and a qualified test deployment remain separate work.
