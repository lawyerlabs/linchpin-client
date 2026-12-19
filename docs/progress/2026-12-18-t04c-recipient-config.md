# T04c — firm recipient URL configuration (production refuses the fixture)

Production builds of the Windows staff pilot refuse to start when the firm
recipient public URL — the address the Share service announces in share links —
is unset, and no build ever announces the synthetic fixture
(`https://recipient.example.invalid`) when a real URL is supplied. The change is
confined to a new `prepare/recipient.rs`, `staff_pilot.rs`, `prepare.rs` and the
launcher; journal/resume semantics, `serve_policy.rs`, `deployment.rs` and
`--recipient-listen` are untouched.

## Mechanism

- `recipient.rs` (new, ungated — the whole policy is pure and network-free, so
  it is exercised on Linux):
  - `public_url(input, staff_hostname)`: `https` only; authority only (any
    path, query, fragment, userinfo or whitespace refuses); optional port
    (all-ASCII digits, 1–65535); DNS host with ≥ 2 labels, each 1–63 bytes of
    alphanumerics/`-`, ≤ 253 bytes total, overall input bound 267 bytes.
    Mirrors `tailscale_auth::valid_hostname` without the `ts.net` suffix rule —
    the firm may use its own domain. A fully-qualified trailing dot is accepted
    and normalized away; the host is lowercased, nothing else is changed.
  - Reserved domains refuse as `Synthetic`: `.invalid`/`.test`/`.example`/
    `.localhost` TLDs (RFC 6761) and `example.com`/`example.net`/`example.org`
    plus any subdomain (RFC 2606). The pilot fixture URL is itself refused.
  - Operator decision #4 (the recipient Funnel runs on a separate node): a host
    equal to the staff device's own hostname refuses as `StaffHost`,
    case- and trailing-dot-insensitive. A different node under the same tailnet
    is accepted.
  - `from_env()` reads `LINCHPIN_RECIPIENT_URL`: unset → `Ok(None)`; present
    but not valid Unicode text → `RecipientError::Input`. Never a silent
    fallback to the fixture.
  - `RecipientError` has five fixed reasons (`Missing`/`Input`/`Invalid`/
    `Synthetic`/`StaffHost`); `recovery()` returns static operator phrases that
    never quote the input — the same contract as owner mail. 6 Linux tests
    cover acceptance/normalization, refusals, decision #4, non-echo and phrase
    existence.
- `staff_pilot.rs` (cfg(windows)): at the top of `start()`, beside the T04a
  owner-mail gate and before any spawn or write — `Some(text)` is validated in
  either build; `None` in production is `PilotError::Recipient(Missing)`;
  `None` otherwise keeps the fixture byte-for-byte. The resolved URL replaces
  the previously hardcoded `--public-url` value in the share container args
  (order and all other args unchanged).
- `prepare.rs`: `PilotError::Recipient(recipient::RecipientError)`, gated
  `#[cfg(any(windows, test))]` like `OwnerMail`/`DeviceHealth`; both exhaustive
  launcher matches armed with `Recovery` + `reason.recovery()`.
- Resume needs no change: the journal's arg-comparing `inspect(..., true)`
  already fails closed when a recorded container's `--public-url` differs.

## Deliberate asymmetry with the owner-mail channel

The recipient URL is not a secret. Unlike `LINCHPIN_OWNER_MAIL` there is no
child-environment-removal invariant and no exposure window; both facts are
recorded as comments on the module. It is read at the point of use (`start`)
rather than threaded through the launcher — see the lane-round fix below.

shortcut: `LINCHPIN_RECIPIENT_URL` env var is the interim recipient-URL input
channel (the same interim as owner mail); upgrade: an interactive Setup prompt.

## Lane-round fix: `too_many_arguments`

The first lane draft threaded `recipient_url: Option<String>` as an eighth
`start()` parameter. The workspace denies `too_many_arguments` (fires above 7),
but `staff_pilot.rs` is `#[cfg(windows)]` — invisible to Linux clippy — and
`windows-installer.yml` runs no clippy, so the violation would have shipped
invisible to every check. Fixed by dropping the parameter: `start()` calls
`recipient::from_env()` itself and stays at the 7-argument bound. The launcher's
draft-time separate `Failed` outcome for a non-text env value collapsed into
the existing `Recovery` arm (`RecipientError::Input`), matching the T04a
treatment of `OwnerMailInput`. Fail-fast timing is unchanged: the gate runs
before `wslc_path()` and every spawn.

## Checks (Linux, `--locked`)

- `cargo fmt --all --check`
- clippy `linchpin-firm-setup --all-targets -D warnings` × 3 (default,
  `production`, `windows-pilot`): 0 warnings
- tests: firm-setup lib **209** default / **211** production (baseline
  203/205 at `5567e66` + 6 new recipient tests), 0 failed

The `staff_pilot.rs` gate, the share-args substitution and both launcher arms
are `#[cfg(windows)]` and were **not compiled or type-checked locally** (no
MSVC linker); they are CI-proven only by this PR's `windows-installer.yml`
runs, which trigger on PRs targeting `prepare/linchpin-client` (this PR's base)
but not on the later `prepare/linchpin-client` → `dev` PR (`release-signing.yml`
also compiles them, but it runs only on `v*` tags — never on PRs).

## Limitations

- This lane configures the **announced** public URL only. Real recipient
  ingress — the separate recipient node, its Funnel (443/8443/10000) and
  forwarding to `--recipient-listen 127.0.0.1:8082` — is T07a; nothing yet
  routes external traffic to the stack.
- Validation is syntax- and policy-only: no reachability probe, no DNS
  resolution, no certificate check against the announced host.
- The hostname-equality refusal covers only the staff device's own hostname;
  other tailnet nodes are accepted (by decision #4 that is the intended
  recipient-node shape).
- IP-literal URLs are refused, IPv4 and IPv6 alike; a recipient URL must be a
  DNS host. IPv4 is caught by a digit-led last label (real TLDs start with a
  letter), covering decimal, short (`127.1`), hex (`0x7f…`) and octal forms. This
  was a two-round review fix: the first draft accepted `https://127.0.0.1` and
  private addresses; the first fix missed hex forms.

## Unproven

- A live recipient journey (a share link opened from outside the tailnet) has
  never run: it needs a tailnet with Funnel and staged services (T11).
- The production gate has never refused on a real Windows machine; the refusal
  paths are Linux-tested as pure functions and CI-compile-proven in place.
- Load-sensitive flake, pre-existing and untouched by this lane:
  `cutover::driver::backup_fixture::tests::rejects_short_late_and_repeated_operations`
  (a 30 ms deadline against a live child process) failed twice under
  concurrent lane load, passed in isolation and in the final matrices. It is
  possibly the same test as the unnamed production-mode flake disclosed during
  #28 — not confirmable, that event captured no name.
