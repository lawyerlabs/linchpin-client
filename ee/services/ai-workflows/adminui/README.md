# Standalone AI admin console (#52)

`public/` is a local, read-only design preview. It does not accept credentials. The separate `ai-admin` command serves HTTPS setup, passkey sign-in, administrator invitations, and optional provider connection settings. It does not serve the preview HTML. Ordinary startup does not mount model controls or run workflows. See [local synthetic workflows](SYNTHETIC-RUNTIME.md) for the explicit loopback-only launch option.

## HTTPS admin mode

Run from this `adminui/` directory on Linux with Go 1.26 or later. This is its own Go module; the parent workflow fixture retains its Go 1.22 module and has no admin dependencies.

**Dedicated hostname required.** Use a publicly qualified DNS hostname that you own and reserve exclusively for this console across **all HTTPS ports**. `__Host-` cookies are scoped to the hostname, not the port; another service on the same hostname can receive or overwrite them. Different paths, ports, or certificates are not isolation. `-dedicated-host` confirms this operator obligation, not a runtime discovery check. The console requires default HTTPS port 443, exact origin and host authority, matching TLS SNI, and an RP ID equal to the hostname. It cannot detect other deployments, listeners, or DNS changes on that hostname. Use a certificate trusted by the admin's browser.

Use direct client TLS to this listener, not a shared proxy, TLS terminator, or source-address-translating ingress. For each authentication ceremony endpoint, rate limits count eight attempts per minute per IPv4 address or IPv6 /64 and 60 globally. Attempts already rejected by the per-client limit do not use the global budget. The limiter uses only the socket peer, never forwarded headers. Clients behind the same NAT share a budget; multiple source networks can still consume the global limit. Keep access limited to the intended admin network; this is not an internet-facing abuse protection layer.

```sh
# Illustrative configuration; substitute your dedicated DNS name and test certificate.
state="$HOME/.local/state/linchpin-ai-admin"
install -d -m 700 "$state"
rp=ai-admin.example.com
args=(-dedicated-host -state-dir "$state" -origin "https://$rp" -rp-id "$rp" -firm synthetic-firm)
go run ./cmd/ai-admin init "${args[@]}"
go run ./cmd/ai-admin issue-code "${args[@]}"
go run ./cmd/ai-admin serve "${args[@]}" -listen 127.0.0.1:443 -tls-cert /path/to/test-cert.pem -tls-key /path/to/test-key.pem
```

Treat the code printed by `issue-code` as a secret. Give it directly to the first administrator; keep it out of URLs, issues, logs and shell arguments. The admin enters it at `/setup`; it expires after 10 minutes and is consumed when enrollment starts. Cancelled or expired ceremonies before enrollment require a replacement code: stop the server, issue a new code, then restart. Completed enrollment closes both setup and the issuance command permanently.

A private Tailscale hostname is compatible with these source-level requirements in principle, but has not been tested. Reserve a dedicated tailnet DNS name (for example, a machine's `.ts.net` name) for this console across all HTTPS ports. Use it as the exact HTTPS origin and RP ID, bind the console directly to its tailnet address on TCP 443, and terminate TLS in `ai-admin` with a certificate trusted for that name. Restrict inbound access with tailnet ACLs or grants to the intended admin clients; do not enable Funnel, proxy through Tailscale Serve, or expose the listener on a public interface. There is no tailnet deployment verification in this slice.

### Invite another administrator

From **Settings**, choose **Verify and create invitation** and use the passkey of the account signed into that exact browser session. Share the displayed code directly with the intended administrator. Give them the plain `/join` page address separately; never put the code in a URL. They enter the code, create their own discoverable passkey, then sign in separately. This establishes an administrator account for the holder of the code, not an independently verified real-world identity.

Each administrator can have one outstanding invitation for 10 minutes. The first browser to start enrollment claims it; that browser must finish before expiry. The issuing account can cancel it from Settings even after enrollment starts, but not after it has been redeemed. Signing out alone does not cancel an issued invitation. If the invitee abandons the attempt, cancel and issue a new code after re-verification. Invitations are deployment-local, stored only as digests in process memory, and invalidated on restart. Redeemed credentials persist with distinct account handles and each sign-in establishes its own session. Invitations can bring the console to 16 administrators, each with their own credential. Account removal and passkey management are not supported.

The process logs successful issuance, cancellation and redemption with an independent correlation ID and opaque administrator handles. Capture and protect these logs if an audit trail must be retained across restarts; the console does not provide a durable audit sink. The logs do not contain codes, code digests, browser cookies, or WebAuthn credential material. Unexpected process exit invalidates outstanding codes and sessions without writing individual cancellation records.

### Operator recovery after lockout

If no administrator can sign in, the trusted deployment operator stops the console and starts it in a private terminal using the usual `serve` arguments plus `-recover`. The command must obtain the state directory's exclusive lock and validate existing enrolled state before it opens a window. Non-test mode refuses redirected stdout. Do not record the operator terminal or run this mode under an automatically restarting supervisor. It prints the one-time recovery code to stdout, separately from audit logs; share it only with the intended administrator, never as part of a URL.

The administrator visits the plain `/recover` address on the same configured HTTPS origin and enters the code. The window lasts 10 minutes; the first valid browser claim consumes the code and must complete a user-verified passkey ceremony before the window closes. The operator can cancel an unused or in-progress recovery by stopping the process and restarting with ordinary `serve`. Expiry, abandonment, or another restart requires a new explicit operator action. There is no HTTP endpoint that opens recovery, no standing recovery credential, and no way to reopen first-admin setup.

Recovery adds an administrator with a distinct passkey, then requires a separate sign-in. The restart invalidates all earlier sessions and invitations. It does **not** remove or revoke existing credentials; previously enrolled administrators can sign in again. This is a lockout procedure, not containment for a suspected compromised passkey. One extra place beyond the invitation cap is reserved for recovery. If every place is occupied, recovery fails closed rather than choosing an account to remove.

Recovery codes, code digests and pending ceremonies never persist; a state restore cannot reactivate them. The new credential persists after successful enrollment. Process audit events record opening, claiming and completing recovery using an independent correlation ID and the new opaque admin handle at completion. Keep stderr in a protected audit sink if retention is required; never capture the recovery code from stdout in that sink. Recovery does not bypass state validation or repair an invalid installation.

### Provider connections (optional)

To enable credential storage, stop the console. As the service account, generate a dedicated 32-byte binary encryption key in a private directory **outside state backups**, then explicitly initialize provider state for this installation:

```sh
# Substitute a new path in a private directory owned by the service account.
key=/private/path/provider.key
(umask 077; dd if=/dev/urandom of="$key" bs=32 count=1 iflag=fullblock conv=excl)
go run ./cmd/ai-admin init-providers "${args[@]}" -provider-key-file "$key"
# Add -provider-key-file "$key" to the normal serve command.
```

The encryption key file must be regular, service-owned, and mode `0600`. Keep the key out of logs, repositories, and shell arguments (pass the path, never the key). `init-providers` requires an initialized admin installation and refuses to overwrite either provider state file. Keep `providers.install` and `providers.enc` together in a cold state backup, and back up the encryption key separately. If either file is missing, corrupt or mismatched, or the key is wrong, startup with `-provider-key-file` fails rather than resetting the connection or audit history. Omitting the flag leaves provider connections disabled without modifying them. Inspect unexpected failures before any restore or reinitialization. The local store cannot detect every rollback; restoring an older valid snapshot from the same installation can restore older credentials. If disaster recovery requires such a restore, keep dispatch off, review and revoke stale keys at the provider, then reconnect and reapprove affected routes.

In **Settings → Provider connections**, acknowledge the data-sharing notice and paste an OpenAI or OpenRouter key. Use **Authorize in browser** on the OpenRouter entry to grant a credential without pasting it. Complete the return in the same passkey session. A saved credential is not tested, approved, or enabled for workflows. Replacing or disconnecting a credential only changes this installation; revoke unwanted keys in the provider's account settings. If the browser reports an unknown result after an OpenRouter exchange, inspect the OpenRouter account and revoke any unused key from that attempt before starting again. Do not log request bodies or callback query strings. See the [integration notes](internal/providerconn/INTEGRATION.md) for local audit retention and workflow composition.

### One live synthetic OpenRouter test (optional)

Before arming a test, verify ZDR-only account and key guardrails with Safety Retention excluded. Obtain separate approval for the exact model and provider family, one completion, one attribution lookup, and a US$0.01 spending ceiling. Use a dedicated stored credential whose remaining provider-enforced spending limit is no more than US$0.01. The console does not read or enforce the account's spending limit; the request adds rate filters and a 256-token completion cap, then checks billed cost if OpenRouter reports it.

Append these flags to the ordinary HTTPS `serve` command with encrypted provider storage enabled (substitute the approved IDs):

```sh
-arm-openrouter-test -openrouter-test-model "$approved_model" -openrouter-test-provider "$approved_provider"
```

In **Settings → Provider connections → OpenRouter**, confirm **Run one synthetic test**. The offer expires after ten minutes and is consumed before attempting to send, including on failure. A restart without those flags disarms it. Restarting with the flags explicitly authorizes a new attempt; do not do this automatically or use a service supervisor that automatically restarts an armed process. Local synthetic mode and recovery mode cannot arm a live test. The browser cannot select a different route, submit text, or supply the credential. Arming binds the test to the credential already stored at startup; replacing or disconnecting it voids the authorization. A replacement needs a new explicit approval and launch.

The result reports the completion, selected route, serving provider, token cap, and billed cost separately. Missing or mismatched generation evidence is inconclusive, even if the completion succeeded. No client text is sent and no workflow is enabled. See [release gates](internal/openroutertransport/RELEASE-GATES.md) before production dispatch.

### State, restart and backup

Use a private mode-0700 directory on a local filesystem that supports `flock`, atomic rename and file/directory sync, with a trusted parent path. One process holds the exclusive lock. `init` is for a new installation only; `serve` and `issue-code` require both state files and never initialize missing state. `installation.json` is separate from `admin.json` and records when bootstrap has been permanently closed. Missing, malformed or mismatched records fail closed, including an old pre-enrollment `admin.json` beside a current enrolled marker. The marker is durably advanced first; interruption between marker and credential writes can make startup unavailable rather than reopen bootstrap.

Bootstrap code digests and expiry live only in `installation.json`. Issuance, replacement and redemption each update that file atomically without rewriting `admin.json`. Restoring only an older pre-enrollment `admin.json` therefore cannot resurrect a consumed or replaced code. Restoring an older **`installation.json`** can still restore an unexpired code before enrollment. After any suspected pre-enrollment restore, keep the listener stopped: if you can confirm this installation never enrolled and the records are consistent, run `issue-code` to invalidate all previous setup codes before serving or distributing the replacement. If enrollment might have occurred, do not issue a code or reinitialize; review the state first.

Take cold backups after enrollment with the console stopped. Preserve both files and their permissions; restore a known-good matching **enrolled** pair for the same firm, RP and origin, never a pre-enrollment pair over an enrolled installation. Local state cannot detect coordinated rollback or deletion of both files, or a rollback to an older credential counter with the same marker. There is no external monotonic state or bypass for invalid state. A mismatched pair or an interrupted first enrollment with no good enrolled backup needs operator review, not a fresh `init` of that installation. This format loads first-admin-only records from the bootstrap slice without migration; it adds optional administrator records to `admin.json` only on successful enrollment. Use an up-to-date binary for backups containing additional admins. Restoring an older credential file can lose additions made after that backup, but cannot restore invitations, which are never persisted. The earlier unpublished format that stored bootstrap codes in `admin.json` is not supported.

The credential public key, user handle and counter persist; the raw bootstrap code, private key and session token do not. Ceremonies are single-use, expire after five minutes and are tied to their purpose and browser cookie. Sessions expire after eight hours or logout. Restart invalidates ceremonies and sessions, but the enrolled passkey remains usable.

### Supported-browser check (local only)

The browser enables passkey controls only in a secure context with the native `PublicKeyCredential` JSON parser/serializer and the relevant `navigator.credentials` method. No serialization or authentication fallback is provided. Current evidence is Chrome **157.0.8103.38** on Linux, driven by Node **26.7.0** and Playwright **1.66.0-alpha-2026-12-10**; no broader browser/version claims are made. The separate `-local-test` mode requires a `.test` hostname, an explicit high port matching the loopback listener, and loopback peers. Do not run other services on the test hostname during the check.

With Chrome, a locally installed Playwright package, Node, OpenSSL and curl available, run:

```sh
PLAYWRIGHT_MODULE=/absolute/path/to/node_modules/playwright bash tests/browser-check.sh
```

The script creates a disposable local certificate, installation and synthetic setup code. It verifies the opt-in launch rejects invalid configurations, then uses Chrome to exercise the synthetic Models and access navigation, test, approval, grant, assignment and withdrawal. A local HTTPS bearer client checks descriptor and run without exposing its token to the browser. The script also uses Chrome virtual authenticators and two independent browser sessions to exercise keyboard enrollment and sign-in, guarded settings, invitation re-verification and additional enrollment, independent logout, and setup closure. It then restarts the same synthetic installation with `-recover` and checks keyboard recovery, sign-in with the new passkey, and closed setup. It also tests the disabled controls when the native JSON methods are missing, provider forms with a synthetic credential, narrow and wide accessibility trees, and the callback's scrubbed URL and authenticated same-origin POST after a simulated cross-site navigation. Local test mode disables outbound OpenRouter exchange; Go HTTP tests verify it with an HTTPS stub. `CHROME_BIN` and `TEST_PORT` optionally override the executable and default loopback port. The only certificate exception in the browser is the temporary certificate's key. No external hosts or credentials are required.

## Static design preview

From this directory, open `public/index.html` in a browser, or serve **only** `public/` on loopback:

```sh
preview_dir=$(mktemp -d)
cp public/*.html public/settings.css ../../../../assets/browser-tokens.css "$preview_dir/"
python3 -m http.server 8052 --bind 127.0.0.1 --directory "$preview_dir"
```

Then visit `http://127.0.0.1:8052/`. The preview uses local HTTP for layout checks only; real setup and sign-in require a supported passkey browser and the configured HTTPS hostname.

## Reuse and provenance

The console serves the repository’s `assets/browser-tokens.css` before `public/settings.css`. The console stylesheet defines a centered entry panel and a two-column settings shell that collapses to a directory above content on smaller screens. The directory is ordinary fragment navigation, not a tab widget: native links, focusable headings, and a skip link work without JavaScript.

Visual reference: first-party `lawyerlabs/linchpin` (`app-linchpin` checkout) at `c571a14e45b2da8c84dbf83097a0c8272cc28f64`:

- `frontend/src/tailwind.css` and `frontend/src/app.css`: white and cool neutral surfaces, navy accent, focus ring, spacing steps, type hierarchy and touch target. The console uses the shared browser roles and falls back to system sans when Geist is unavailable.
- `frontend/src/lib/components/settings/{SettingsShell,SettingsDirectory,SettingsPageFrame}.svelte`: grouped directory, desktop sidebar and padded content frame.
- `frontend/src/routes/login/+page.svelte` and `frontend/src/lib/components/settings/{PersonalPasskeys,ProviderKeys}.svelte`: centered sign-in, passkey management and provider status/action layout.

The local #52 design export was a flow reference only. The HTML, CSS rules and copy are original; no upstream code blocks, component markup, images, icons, font files, or prototype exports are distributed here.

## Preview checks

Check the three pages at narrow and wide widths. From sign-in, use Tab and Enter to reach setup and the settings preview. In settings, the first Tab exposes the skip link; activating it moves focus to the content. Every directory link should focus its matching heading. The disabled passkey button is not in the tab order. Only local static assets should load; nothing should ask for a code, passkey or provider key.

## Wiring order

1. Review the HTTPS admin boundary and its storage, single-process assumptions and native browser requirements before extending it. Run `go test -race ./...` and `go vet ./...` separately in `ee/services/ai-workflows` and `ee/services/ai-workflows/adminui`. The admin module tests verification, scoping, expiry, replay, concurrent first-admin finish, client limits, logout, restart, fail-closed state handling, invitation cancellation and operator recovery.
2. Decide on durable audit retention and credential revocation separately. Keep signed AI entitlement independent of human enrollment and sessions.
3. The opt-in local synthetic mode composes the admin console and workflow adapter with one admission gate. Before enabling any real dispatch, address the production limits in [the synthetic runtime notes](SYNTHETIC-RUNTIME.md).
