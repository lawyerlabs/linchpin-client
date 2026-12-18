# Synthetic workflow runtime (#53)

`ai-admin serve -synthetic-workflow-config /absolute/private/workflows.json` explicitly enables the local stub service. Without this flag, Models and access stays hidden and the model and workflow routes are not mounted. The root Go fixture is independent and unchanged.

## Launch and verify locally

Use a disposable, service-owned directory and a browser-trusted local certificate for a dedicated `.test` hostname mapped to loopback. The certificate's hostname, RP ID and HTTPS origin must agree; the loopback listener's explicit port must match the origin. These steps run from `adminui/` on Linux. Keep both private configuration and key files outside the repository. Only use placeholders and synthetic text.

```sh
work=$(mktemp -d)
install -d -m 700 "$work/state"
(umask 077; openssl rand -out "$work/provider.key" 32)
args=(-local-test -origin https://admin.example.test:18452 -rp-id admin.example.test -firm synthetic-firm -state-dir "$work/state")
go run ./cmd/ai-admin init "${args[@]}"
go run ./cmd/ai-admin init-providers "${args[@]}" -provider-key-file "$work/provider.key"
go run ./cmd/ai-admin issue-code "${args[@]}"
(umask 077; token=$(openssl rand -hex 32); printf '{"apps":[{"token":"%s","surface":"docs"}],"routes":[{"provider":"openai","model":"stub-model","route":"pinned","test":"completion"},{"provider":"openai","model":"stub-model","route":"catalog","test":"access-only"}]}\n' "$token" > "$work/workflows.json")
go run ./cmd/ai-admin serve "${args[@]}" -listen 127.0.0.1:18452 \
  -provider-key-file "$work/provider.key" -synthetic-workflow-config "$work/workflows.json" \
  -tls-cert /path/to/local-cert.pem -tls-key /path/to/local-cert-key.pem
```

The absolute config path must name a regular, service-owned mode-`0600` file of at most 64 KiB. Configure distinct random app tokens (32–128 base64url characters) and explicit provider/model/route tuples; `test` is either `completion` or `access-only`. Pass the file path, not the token, to the command. Keep tokens out of logs, screenshots, shell arguments and browser requests. Test provides the fixed prompt `Reply with the word ready.` to the local stub. The built-in stub ignores the prompt and returns the outcome configured for the selected provider/model/route tuple. `access-only` simulates access without completion and cannot run a rewrite. `completion` simulates completion; a successful rewrite returns the fixed text `Please reply by Friday.` regardless of the selection. Both outcomes are labeled simulated. No provider is contacted, and neither outcome verifies credentials, a model route, or privacy settings.

1. Enroll at `/setup` using the private setup code, then sign in. In **Settings → Provider connections**, acknowledge the notice and save a placeholder OpenAI key. Browser authorization and vendor calls remain disabled in local test mode.
2. Follow **Models and access**. Test `stub-model` on `catalog` to see an access-only result, then test it on `pinned` to see the simulated completion. Separately approve `stub-model` on `pinned`, grant the catalog entry to `docs`, and assign it to Rewrite selection. Removing the assignment leaves the grant intact but denies runs.
3. A synthetic app should read the token from the private config, send it in `Authorization: Bearer …` to `GET /v1/workflows/rewrite-selection/descriptor`, and submit its returned `policy_revision` to `POST /v1/workflows/rewrite-selection/runs` with `input: {"text":"Synthetic selection.","goal":"make-concise"}`. The [local browser check](README.md#supported-browser-check-local-only) exercises these exact CLI and HTTPS paths without exposing the bearer in its argv or browser UI.

The equivalent in-process entrypoint is `OpenSyntheticRuntime(Config, SyntheticOptions)`. Both entrypoints need an initialized admin installation and its independently initialized encrypted provider store.

The Console applies its regular TLS SNI, Host and peer checks to both route families. `/settings/models` requires the passkey session; POST also requires one exact, configured HTTPS `Origin`. `/v1/workflows/rewrite-selection/{descriptor,runs}` requires a configured bearer app grant. Authenticated admin mutations and snapshots run under the shared gate and then the Console state lock, taking the provider store lock only for local metadata or resolution. Workflow authorization captures the exact firm, reference, generation, model and route under that same gate. The trusted stub sees the binding metadata, not the key or provider URL, and runs outside the locks. Synthetic Test uses a fixed prompt and rechecks admin admission before showing its result. The store remains authoritative for current disclosure and credentials.

## Exercising two apps for #54

1. Initialize one private temporary admin installation, initialize its provider store with a fresh synthetic storage key, and set up an administrator. Open the runtime once with two `SyntheticApp` values (different test tokens and surfaces, e.g. `docs` and `sign`), one explicit `SyntheticRoute` provider/model/route tuple, and a `Rewrite` stub that records call counts and the key-free `SyntheticBinding`. Serve the returned runtime over the configured loopback HTTPS listener or drive its real mux with TLS-shaped local test requests. Use the existing provider Settings route to save a synthetic key; do not call real providers.
2. With the admin session and exact Origin, GET `/settings/models` for the opaque connection option, then POST separate `approve`, `grant`, and `assign` forms. Approve the shared model once; grant and assign it to each surface independently. Testing is optional and changes no permissions. Each app must GET its own bearer-authenticated descriptor, then use that response's revision in its POST to `/v1/workflows/rewrite-selection/runs`. Verify both typed responses and a shared binding with no secrets in browser or app responses.
3. Use `SyntheticRuntime.RevokeApp` to revoke only one test credential, `ungrant` to remove only one surface's access, and `revoke` to remove the model across both. Check independent behavior, wrong app tokens, stale revisions after rotation, disconnected or replaced refs, and zero additional stub calls on every denial.

Mounted tests reject stale workflow revisions before any execution stub call. A test admitted before rotation or disconnection can make its one bound stub call; response admission discards that stale result without a retry or fallback. Historical provider data-sharing acknowledgment is a separate boundary: the provider-store disclosure-upgrade test retains history but denies lookup and resolution until reacknowledgment. The mounted tests do not simulate upgrading the deployed notice.

Provider state is encrypted and durable. Model policy and configured app grants are ephemeral and start empty on each assembly except for explicitly configured app tokens; grants are stored only as token digests in memory. A production startup, licensed call gating, real routed transport, durable catalog/grant lifecycle and model-action audit are not implemented. The nested admin module uses a same-checkout `go.mod` replacement; include both modules when building from a pinned revision.
