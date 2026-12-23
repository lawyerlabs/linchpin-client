# Private External Plugins service

The service handles existing HTTPS backends and persists raw manifests,
exact approvals, installation state, access grants, and redacted audit
events in SQLite. Container lifecycle belongs to the host runner. On each
staff call, delegated Auth admission comes first, followed by the LM1
module receipt, readiness and exact approval, staff access, wire inputs,
and single-use confirmation for a write. The service checks the live
receipt and the same installation and grant generation before disclosure.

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
| `canlii_key_mount` | Optional directory for the projected `firm.canlii`/`api_key` file, bind-mounted read-only into the CanLII container at `CANLII_API_KEY_FILE` |

For CanLII, set the destination to the complete HTTPS URL ending in
`/v2/action`. The service checks `GET /healthz` on the same HTTPS origin
with the same dedicated bearer, and expects 204. Dispatch sends only the
valid wire v2 action JSON and the backend bearer. The CanLII API key belongs
in the separate backend mount. Keep the database, receipt and all bearer
files in protected deployment state.

Key routes (management only): `PUT /management/v1/packages/{id}/keys/{secret}` sets a key, `DELETE` removes it, and `GET /management/v1/packages/{id}/keys` reports only `configured`/`missing`. A required key that is missing makes staff calls return `503 setup_required`. The CanLII key is also projected to `canlii_key_mount` when configured.

Operator rule for CanLII: start the CanLII container with the plugin service's user ID (`--user <uid>:<gid>`), because the projected key file is readable only by its owner; the image's default user 10001 gets `setup_required` while a key is set. Mount the backend token in a separate directory from the key mount.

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
`GET /staff/v1/plugins/{id}`. Post the exact wire v2 action to
`/staff/v1/plugins/{id}/actions/{action}`. For an explicitly confirmed
write, post the same JSON to that action's `/confirm` route first, then
include the returned token in the `Linchpin-Plugin-Confirmation` header for
one dispatch. Do not automatically retry a write with an unknown outcome.

Test with `scripts/cargo-local.sh test --locked -p linchpin-plugins-service`.
The integration test uses the frozen approval fixtures and an injected
synthetic backend. Browser and key-management wiring, container lifecycle,
and a qualified test deployment remain separate work.
