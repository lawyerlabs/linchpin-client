# Shared Admin and Auth integration

The initial import is the complete `services/ai-workflows/` subtree from
`f01177f252ea1f0e5245a63ed7932fc48699697d` on monorepo `dev`. The import
does not include Word, PDF, workflows, or runtime state. The outer Go
module builds independently. The nested Linux `adminui` module uses its
checked-in `replace … => ..` and pins OpenRouter SDK, WebAuthn, CBOR and OS
dependencies in its own lock information. Keep its NOTICE and the release
gates recorded in #87. This work does not authorize redistribution or provider
traffic.

| Component | Ownership and decision |
| --- | --- |
| Workflow admission and execution | Keep the existing Go workflow package and in-process admission gate. Resolution binds the exact connection generation, model and route before releasing admission for provider IO. Auth and policy must never hold that lock across external requests. The policy owner rejects stale revisions and mismatched results. |
| Provider configuration and lifecycle | Keep the encrypted provider store and its installation lock. Its bounded lifecycle ledger is persisted atomically with connect, rotate and disconnect. The current bound is 1024 events. The encrypted snapshot is current state and bounded history. |
| Model management | Keep the model policy and existing controller operations. Test, approve, grant and assign have different effects. The synthetic runtime keeps policy and grants in memory, and it is not a source of durable model history or production authorization. |
| Prototype identity and pages | Preserve the existing WebAuthn, invitation and recovery console as first-party source. The new activity adapter does not open the console or serve its login routes. Its remaining uses are preservation and explicit synthetic testing. Do not use the prototype login as shared Auth. |
| Native Admin | Extend the existing Rust workspace at Activity & audit → AI activity. Provider credentials and durable provider state stay with the Go service. There is no browser UI in the native app. |

Keeping both Go modules preserves the tested commercial provider, policy,
and storage boundaries without an FFI layer or a port of credential handling.
Independent deployment may become useful once Auth defines its admission and
revocation contract. Until then, any composition which shares provider state
must also share the installation lock and admission authority.

## Provider status and activity boundary

`adminui.OpenSharedAIReads` opens the existing installation exclusively. The
origin, firm and legacy RP ID are existing storage bindings and must match
the original installation. An operator must stop the old process before the
read-only composition can obtain ownership. To exercise workflows and
authorized activity reads against one open installation, the local
`SyntheticRuntime.SharedReads` handler borrows the runtime's provider store.
The runtime retains exclusive ownership and shuts down both workflow and
shared read access when it closes. The host mounts the borrowed handler on
the private staff surface and supplies shared Auth admission. The standalone
legacy listener does not mount it and legacy cookies do not authenticate to it.
A change to the storage bindings requires an explicit migration with backup
and rollback. No migration was performed.

Mount the resulting handler only on an authorized private staff listener.
It serves `GET /v1/admin/ai/activity` with no-store responses. A successful
response contains an `events` array in commit order, empty if the ledger has
no retained events. Missing or invalid credentials return 401. Failed admission
returns 403. Authority or ledger unavailability returns 503. The host must
supply its shared Auth authority. Identify returns a server-derived firm,
user and session. Admit revalidates permission, active membership, expiry
and revocation while holding the authority for the ledger read. The borrowed
handler takes the runtime mutex and checks availability inside that admission,
then takes the store mutex for the snapshot. It does not take the workflow
admission gate or call the legacy session authorizer. Neither
caller headers nor a network address establish identity. There is no
production mount or token issuer in this change.

`GET /v1/admin/ai/providers` requires distinct provider-status permission.
It returns only the names of currently usable provider connections in a
`providers` array. An empty array means no usable connections. Stored
connections lacking a current disclosure acknowledgment are excluded. The
read uses the same installation owner and current Auth admission, makes no
provider request, and returns no keys, connection references, or generations.
It does not establish provider reachability.

The synthetic runtime also serves `GET /v1/admin/ai/models` with a separate
model-read permission. It projects the same model configuration snapshot
used by the legacy model controller. The response contains the synthetic
flag, catalog model IDs and labels, and each surface's grants and rewrite
assignment. An assignment remains visible when its connection is unavailable.
Connection availability reflects the local binding and disclosure state, not
provider reachability or permission to run a workflow. The response excludes
provider keys, connection references, route bindings and generations. The
standalone activity owner returns unavailable because it has no model policy.
Policy writers must hold the workflow admission gate as well as the runtime
mutex. The read uses the runtime mutex and the policy's shared snapshot lock.
This route accepts reads only. It does not persist or mutate model policy.

For local verification, `SyntheticRuntime.SharedModelTests` can separately
mount `POST /v1/admin/ai/model-tests` on a loopback HTTPS listener.
It accepts a single form field, `model_id`, naming an approved catalog entry.
It requires its own staff admission and sends only the controller's fixed
synthetic input to the configured stub. Admission pins the catalog approval
version and exact provider connection generation. The stub runs outside
admission, then the service rechecks staff permission, the approval version,
and the connection generation before disclosing a result. The route returns
only simulated outcomes. It does not approve, grant, assign, or change a
provider connection. The ordinary listener does not mount this route.

The activity response includes only a timestamp, provider and fixed lifecycle action.
It excludes actor/session identifiers from the legacy ledger, credentials,
connection references, prompts, responses, attachments and document content.
Shared actor attribution requires an agreed and migrated identity binding.
The API does not expose conversation history, model action history, production
execution history, latency, token use or cost.

The local stub runtime also records completion outcomes for admitted
rewrite-selection calls. These appear in a separate `synthetic_runs` array
with a completion timestamp, provider name and success flag. A timeout,
provider error or blank result is recorded as failure with no provider error
text. Denied or stale requests and model tests are excluded. A storage failure
does not change the result of an already executed call or trigger a retry.
The runtime logs a fixed storage error message. These records are retained
outcomes, so a crash or a failed write can leave gaps.

The encrypted snapshot keeps at most 1024 synthetic outcomes independently
of the existing 1024 provider lifecycle events. Older snapshots open with
no synthetic outcomes and require no binding change. After recording an
outcome, an older binary with the strict pre-change schema cannot reopen the
snapshot. Before enabling this local runtime on an existing installation,
take a stopped-service backup of the complete installation, including its key.
Rollback to the old binary requires restoring that backup with the service
stopped. Changes made after the backup would be lost.

A Linux rehearsal built the provider store tests from the original import
`88884ef45` and integrated revision `0edaa5593`, with a one-off synthetic
fixture in disposable archives. The current reader opened the original
snapshot without changing its bytes. After one synthetic record was saved,
the current reader retained it across restart and the original reader rejected
the updated schema. Restoring the stopped-service backup in a separate
directory let both readers recover the original provider and lifecycle
history. Opening the restored state with a different origin failed closed.
This exercise copied only the fixture's encrypted snapshot, installation
marker and temporary key. It did not migrate a real installation or authorize
changes to any binding.

The native task displays unavailable until shared sign-in and service
integration exist. Its explicit recovery fixture renders the same typed
activity response used by the service contract. The native activity decoder
rejects unknown fields, providers and actions, and bounds both the response
size and its two activity record counts. Adding a new wire field or enum value requires
coordinating the native decoder change with the service. It does not use the legacy cookie or a shared static key.

## Integration gates

- #181 and #184 must settle the staff identity, audience, permission and
  revocation boundary before the private listener or Admin client can be
  wired. A lock or a connector header is not Auth.
- Provider and model writes remain with the existing owner. Add shared
  Auth permission checks to each operation only when that contract exists.
  Do not expose credential resolution or silently translate a provider
  test into approval, grant or assignment.
- A later slice can record model changes and real execution outcomes at the actual
  authorization and execution boundaries. An activity read cannot infer missing
  model history or usage from provider lifecycle events.
- Use the exact Go module versions and temporary synthetic state.
  From `ee/services/ai-workflows` and then `ee/services/ai-workflows/adminui`,
  run `go test -race ./...`. The nested module pins Go 1.26.10.
  Keep Go's module cache separate from service state. The activity test starts a
  temporary TLS listener, exercises the authorization boundary with synthetic
  identities, and reopens the same temporary installation to verify persistence.

## Contract for the next integration increment

The permission names and grants still require agreement with the Auth owners.
The AI service needs an AI-audience staff principal carrying firm, user and a
revocable session or device binding. A credential lookup failure is distinct
from a revoked credential. Check product permission and membership during
the AI service's admission step. Apply the same checks to native Admin and
direct API calls.

| Operation to authorize | Existing owner | Required behavior |
| --- | --- | --- |
| Read provider and model configuration | Provider store metadata and model policy snapshot | Independent read permissions cover each projection. The model read is available only in the synthetic runtime until a production policy owner is composed. |
| Connect, rotate or disconnect a provider | Provider store and connection flow | Retain disclosure and single-use callback checks. Revalidate the bound actor and connection state before commit. Resolve credentials only in the service. |
| Test an exact model route | Model test preparation and result admission | Capture the connection generation, model and route under admission. Run the test outside admission. Recheck membership and the captured binding before returning the result. |
| Approve or revoke a catalog entry | Model policy | Update only the allowed catalog. Report the result independently of provider testing and surface configuration. |
| Grant or withdraw surface access | Model policy | Validate the surface and catalog entry. Revoke effective access and any affected assignment according to policy. |
| Assign or clear a model for a surface | Model policy | Validate the current approval and grant at commit. Reject a stale or unavailable binding. |
| Read retained provider activity | Provider ledger via the activity adapter | Return only allowlisted metadata. Keep unauthorized, denied, empty and unavailable results distinct. |

The local Auth #186 candidate at `0758b4c7c` adds native sign-in and
a device principal lookup. The lookup checks token expiry, device revocation,
and active membership. Disabling a member revokes the member's devices and
pending native codes in the same Auth transaction. This candidate is outside
the combined branch. Its `/native/session` response identifies the user and
device. It supplies neither an AI audience nor an operation-specific grant.

Before composing the services, Auth and AI owners need to agree on three
points:

- Bind a trusted Auth installation to the AI installation and validate that
  binding at admission. The Auth candidate's singleton database key `firm`
  is local to each installation and cannot distinguish two Auth issuers.
- Specify what credential the AI service may accept and what each read or
  mutation requires. A successful native session lookup alone cannot grant
  access to provider configuration, model tests, or the activity ledger.
- Specify how disablement orders against AI admission. An HTTP lookup is a
  point-in-time check and cannot hold authorization across a Go callback.
  Agree the ordering and authority-unavailable behavior before enabling
  product calls. Recheck before returning a model-test result, and keep
  provider IO outside admission.

Qualify the agreed boundary using two synthetic Auth installations with
the same local firm key. Reject credentials from the wrong installation
and the wrong audience. Exercise disablement before admission and while a
stub model test is in flight. The first case must start no provider work.
The second must reject the late result after revocation.

If shared Auth can retain the existing storage bindings, keep the original
encrypted provider state and activate the new listener only after the old owner
stops. Do not import passkeys, recovery codes, invites or sessions from the
prototype. If a binding must change, plan an offline, service-owned migration
that takes the same exclusive locks, verifies and backs up the old records,
then re-encrypts the provider snapshot against the new binding without exporting
plaintext keys. Verify it by reopening the new snapshot before cutover. Keep the
original backup and old bindings for rollback, with the new listener stopped
before restoring them. Historical actor IDs remain legacy IDs until the firm
can verify a mapping. The activity response omits them.

## Independent Linux build and test evidence

Import commit `88884ef45` contains only the AI subtree. Its Git tree object
`2e9a01e6b81c768954f0d7cf70227b3be722a44a` matches the tree at the original
source revision. The integration through `e34ea01c8` retains both module
manifests, the nested module's relative dependency on its parent, and the
imported notices and licences.

On Linux, both revisions independently passed the same archive-only check
with Go 1.26.10 and a populated local module cache. The archive contained only
`services/ai-workflows/`. Neither build resolved dependencies from the parent
repository or required Word or PDF sources.

```sh
revision=e34ea01c8 # use 88884ef45 to repeat against the unchanged import
scratch="$(mktemp -d)"
git archive "$revision" services/ai-workflows | tar -x -C "$scratch"
for module in services/ai-workflows services/ai-workflows/adminui; do
  (
    cd "$scratch/$module" &&
    GOWORK=off GOTOOLCHAIN=local GOPROXY=off go build -mod=readonly ./... &&
    GOWORK=off GOTOOLCHAIN=local GOPROXY=off go test -mod=readonly -race -count=1 ./...
  ) || exit 1
done
```

The archive check covers the Go packages. The Rust probe below exercises the
synthetic composition separately. Shared production Auth, protected writes,
Windows and macOS builds, and human screen-reader checks remain open.

## Native activity TLS probe

`AiReadClient` reads the fixed AI activity path using platform-trusted
HTTPS. The eventual Auth host supplies the verified origin and a current
ASCII AI-scoped bearer credential for each call. The client owns no credential store,
uses no environment proxy or redirects, and bounds the body before decoding.
It reports sign-in required, permission denied, service unavailability,
transport failure, and invalid data separately. The native activity task
accepts a reader bound to one staff session and runs each read off the UI
thread. On sign-out, disablement, or a firm change, the Auth host must clear or
replace that reader. This removes visible records and discards any pending
result for the old session. The standard launch supplies no connected reader
until shared Auth can provide the origin and current credential.

To verify the client locally on Linux, from the repository root build the
probe and invoke the Go test against it:

```sh
cargo build --locked -p linchpin-admin --example ai_activity_probe
probe="$(pwd)/target/debug/examples/ai_activity_probe"
(cd ee/services/ai-workflows/adminui &&
  go test -race -count=1 -run '^(TestSharedAIReadsEnforcePermissionsAcrossRestart|TestSyntheticRuntimeMux)$' . \
    -args -native-activity-probe "$probe")
```

Use the full example path inside `CARGO_TARGET_DIR` when using a custom Cargo
target directory. The Go test binds a temporary loopback TLS listener and
provides its certificate in the probe process's isolated trust environment.
It exercises the actual activity handler with synthetic staff identities
and temporary encrypted storage. Fault responses injected by the test
cover redirects, oversized and unexpected JSON, and service unavailability.
A second probe with empty trust verifies certificate rejection. The trusted
probe also opens the native Admin task in its egui/AccessKit test harness,
loads the real HTTPS response, and verifies that replacing the session during
a read keeps its delayed result out of a denied session. It then clears the
session and checks the unavailable state. The synthetic runtime probe also
opens System & backups → AI model configuration and reads its existing model
policy over HTTPS. It verifies connected and disconnected assignments and
that replacing the staff session clears both activity and model results.
The model-test scenario mounts the synthetic-only test route beside the model
read route. Native Admin exposes the test control only when its host supplies
a test operation and both the reader and the loaded configuration are
synthetic. The operation posts the selected catalog ID to literal loopback
HTTPS. The probe checks separate test authorization, a clearly labeled
simulated result, unchanged model policy, and stale-result discard on reload.
The default launch leaves synthetic tests unavailable. No system trust
settings are changed.

Native Admin shows provider names with current disclosure acknowledgment under System & backups → AI provider
connections. Its session supplies a separate reader, and the service
requires provider-read permission for each request. The response contains
provider names only. Saved state does not assert current provider health.
Replacing the staff session clears the names and disconnects the old worker.
The TLS probe checks empty storage, recovery from unavailability, retained
results during navigation, and denial after replacing the session.

A synthetic model-test conflict returns HTTP 409 with a fixed JSON outcome.
`target_unavailable` means the requested entry could not be admitted.
`stale_result` means the service discarded the result after the approval or
connection binding changed. Native Admin renders the outcomes separately.
