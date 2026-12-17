# Firm apps: form action wire contract v1 (proposed)

This contract is for ordinary form actions using `status/v1`. It does not give access to documents or define the Sign and AI provider contracts. Manifest `schema: 1`, package `version`, and wire version `1` are independent. Reject unsupported versions rather than falling back.

## Destination and request

Only an explicit button activation may start submission. Bind each grant to the exact package digest, action ID, operation, resolved destination configuration, and exact set of input bindings. Do not combine a grant for one action with bindings approved for another action, even when both name the same operation. Before sending, show the actual bound values and effective destination in host-owned UI and require the user to affirm that snapshot. If any sent value, binding, destination, or applicable policy changes, discard the confirmation and require fresh review. A failed local check is **not sent**; it is not an unknown remote outcome. POST to the administrator-configured HTTPS endpoint; synthetic local tests may use a literal loopback endpoint. Never take the endpoint, headers, credential, or HTTP method from the manifest. Do not follow redirects. Caller credentials and transport trust are deployment configuration, not part of the package or request JSON. The service independently authorizes the caller and operation; do not accept a package ID as authentication.

Send a single UTF-8 JSON object with `Content-Type: application/json` and these exact members:

```json
{"version":1,"operation":"intake.create","inputs":{"request":"Synthetic intake"}}
```

- `version` is integer `1`; `operation` is the approved action's operation name. `inputs` contains exactly the approved action's bound IDs, including an empty object for no inputs. No document content, path, window ID, or unbound field is added by the host.
- A bound text field is a string (up to 4 KiB UTF-8); a bound choice is a declared option ID string. A rows value is an array of at most the declared `max_rows`, in displayed order; each row is an object with exactly the declared column IDs and scalar values. Empty text and empty groups are allowed by the transport; business validation belongs to the service. An unset choice blocks the request rather than being omitted or sent as `null`.
- Cap the encoded request body at 64 KiB and the encoded response body at 4 KiB. Reject extra members, duplicate keys at all levels, unexpected types, and trailing data. No background dispatch, payload logging or automatic retries for this contract.

## Response

Exactly one UTF-8 `application/json` object; never render arbitrary service text, markup, or response fields as UI. A `200` must contain exactly the result variant below. Other documented statuses must carry the matching error variant. The result reports acceptance by the named operation, not delivery, signing, or completion of a later process.

```json
{"version":1,"result":{"type":"status/v1","status":"accepted"}}
```

```json
{"version":1,"error":{"code":"invalid_input"}}
```

| HTTP status | Error code | Meaning |
|---|---|---|
| 400 | `invalid_input` | Request was not valid for the operation; no change made. |
| 401 or 403 | `not_authorized` | Caller not allowed; no change made. |
| 404 | `operation_unavailable` | No matching operation ran. |
| 409 | `rejected` | Operation declined the request; no change made. |
| 503 | `unavailable` | Service did not execute it. Only return this typed error when non-execution is known. |

Treat a lost, oversized, malformed or incompatible response, a mismatch between HTTP status and typed error code, or any undocumented HTTP status as **outcome unknown** after dispatch. A change may have occurred. The host reports that uncertainty without retrying. Recheck current policy and the open pane instance before showing a reply; disabling a package cannot undo a request already received by the service.

## Synthetic fixture trace

[`fixtures/intake.json`](fixtures/intake.json) is original synthetic content. `Start intake` opens a pane with one text field, a submit button, and a status label. `Submit request` invokes `intake.create` on the approved destination for `firm-intake`; the request above contains only the text entered in `request`. Nothing happens on opening or typing. This file contains no destination, secret or document capability. The #80 validator tests this exact file; installation and dispatch are #81 and #82 respectively.
