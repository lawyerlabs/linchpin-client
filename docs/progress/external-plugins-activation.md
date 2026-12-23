# External Plugins activation and renewal

Issue: lawyerlabs/linchpin-ops#103. Spec section 7, criteria 16 and 20.

## Behaviour

An administrator opens Settings, External Plugins. The Installed page offers an
activation code form and Get the current receipt. Both work in every module state,
including active. They need no JavaScript. The code field has a label, disables
autocomplete, and is never filled from a submitted value. No page shows a receipt.
The existing page styles provide keyboard focus. Status answers receive focus.

Each submitted form checks the administrator session, exact Origin, configuration,
and form values, in that order. A management inventory read then proves that Auth
and the plugin service accept this administrator. Only then does the app call the
licensing authority. Staff, cross-origin requests and a failed preflight spend no code.

The module routes use the deployment ID and the base64url enrolment credential,
not its hash. Activation also sends the code. Get the current receipt fetches the
stored receipt. It does not renew. A retry of an accepted code returns the current
receipt without adding time. The app never retries a code on its own.

A lost licensing answer may have spent the code. An accepted licensing answer
followed by a failed or lost install says that the install is not confirmed.
Both answers direct the administrator to Get the current receipt. A 403 on
activation names both possible causes: the code or the credential was refused.
Other messages distinguish a missing link, the term limit, rate limits and an
unavailable authority. Errors never include an upstream body.

Missing, active, expired and unavailable receipts have separate inventory states:
`not_activated`, `active`, `expired`, `unavailable`. Active adds no warning.
Missing staff calls return `503 module_not_activated`. The app renders the normal
Page not found page and hides Plugins in navigation. It learns this installation-wide
state from existing admin and staff replies. Other pages make no new calls.
After restart the state is unknown and navigation shows until a reply updates it.
Expiry still returns `503 module_inactive`. Staff see Plugins are paused.
Renewal preserves keys, approvals and staff access.

## Receipt route

`PUT /management/v1/receipt` accepts only `{"receipt":"…"}` under the normal
64 KiB JSON request limit. Auth Manage admission comes first. An active module
is not needed. Success is 204 with no body and `Cache-Control: no-store`.

Runtime uses `ReceiptFile` for both install and each active-module check. It uses
`verify_module` without changing the verifier. Only a current `external_plugins`
receipt for the configured deployment and keyring can be installed. An older
revision is refused, even when the installed receipt expired. Identical text at
the same revision succeeds without writing. A final newline in an operator's file is ignored. Different text at that revision is
refused. Missing or readable but unverifiable installed bytes may be replaced.
Other read errors block replacement and report unavailable.

A mutex serializes installs. Each write creates a random, create-new temporary
file beside the receipt with mode 0600 on Unix, writes and syncs it, renames it,
and syncs the folder. The old or new complete file survives a crash. Failed
attempts remove only their own temporary file. The next replacement removes
reserved random leftovers without following links. Keep that filename prefix
for service use only: `<receipt filename>.install-` plus 32 base64url characters.
Validation refusals leave the receipt byte-identical.

Audit uses fixed decisions: `receipt_install_requested`, `receipt_installed`,
`receipt_install_refused`. It records the administrator, no receipt or code.
Intent is saved before the write. A crash can leave only the intent. An audit or
folder-sync failure after rename can mean that the receipt was installed; fetch
recovery is safe in that case too.

## Configuration

Reuse `licence.origin`, `licence.deployment_id` and `licence.credential_file` in
the app. The licence origin uses HTTPS. Licence delivery may be configured with
plugin management alone; Sign and Share plan admission is not required for this
module. Existing bundle operations keep their own admission checks.

The app's licence deployment ID, the plugin service's `deployment_id`, and the
licensing enrolment must match. The service also needs `receipt_keys` and
`receipt_file`. The folder of `receipt_file` must exist and be writable by the
service. Protect the folder from other users. The service creates no folder
and changes no credentials. Without licence configuration the page asks the
deployment operator to configure it.

The file stays a plain LM1 receipt. Backup's `module-receipt` component reads
the same bytes. The backup test now stages a file made by the real installer.

## Limits

No checkout, payment, new dependency, receipt-verifier change or container runner
is added. There is no new unauthenticated route. Browser and real Auth/TLS
qualification remain separate. File mode and directory durability are exercised
on Unix; native Windows durability is not qualified here. Synthetic app receipt
fixtures expire on 2031-01-01; replace them with new synthetic vectors before then.

## Tests per gate

All Rust tests remain in the existing `tests/it/main.rs` binaries. New test
modules are `ee/services/plugins/tests/it/receipt.rs` and
`services/app/tests/it/plugin_activation.rs`.

| Gate or criterion | Automated evidence |
|---|---|
| Activate then upload without restart | `activation_then_upload_works_without_restart` |
| Renew after expiry, keep keys, approvals and staff access | `expiry_then_renewal_keeps_keys_approvals_and_staff_access` |
| Criterion 20: reject altered, expired, older, wrong module or deployment | `altered_signature_keeps_the_installed_bytes`, `expired_receipt_keeps_the_installed_bytes`, `older_revision_keeps_the_installed_bytes_even_after_expiry`, `another_module_keeps_the_installed_bytes`, `another_deployment_keeps_the_installed_bytes` |
| Unknown key and changed text at one revision | `unknown_key_keeps_the_installed_bytes`, `same_revision_different_signed_text_keeps_the_installed_bytes` |
| First install, repeat, 0600, invalid installed file, I/O failure, crash leftovers, concurrency | `installs_from_nothing_and_repeat_does_not_replace_the_file`, `unverifiable_installed_bytes_can_be_replaced`, `an_installed_file_read_error_blocks_replacement`, `a_leftover_temporary_file_does_not_block_install`, `concurrent_installs_never_roll_back_a_revision` |
| Staff and origin refusal | `staff_and_cross_origin_activation_never_contact_either_service`, existing `every_route_needs_an_administrator`, `every_change_needs_the_exact_origin` |
| Refused session or unavailable plugin service spends no code | `refused_sessions_and_unreachable_plugin_service_never_spend_a_code` |
| Config and form checks before service calls | `form_validation_and_configuration_precede_the_management_read` |
| No private values in responses, headers, logs, audit or errors | `module_errors_are_specific_and_never_echo_private_values`, `module_http_failures_are_redacted_and_map_the_authority_statuses`, `receipt_route_checks_manage_first_and_audits_each_result_without_secrets`, recovery and success tests also check redaction |
| Lost install or licensing answer | `lost_install_after_an_accepted_code_recovers_by_fetching_the_current_receipt`, `lost_licensing_answer_can_recover_without_reusing_the_code`, `failed_install_before_delivery_recovers_by_fetching_the_current_receipt`, `a_refused_receipt_keeps_the_installed_file_and_offers_fetch_recovery` |
| HTTP module body contract | `module_http_request_bodies_use_the_credential_not_its_hash` (loopback only) |
| Staff hidden before activation; no extra navigation calls | `not_activated_hides_staff_pages_and_navigation_without_extra_calls` |
| Forms in all states | `activation_forms_remain_available_in_every_module_state` |
| Criterion 16: installed receipt backs up and restores | `backup_restore_preserves_approvals_keys_and_receipt` (explicit run; existing Go-toolchain gate) |
| Synthetic automated tests for each behavioural gate | The tests above; no real keys or client data |
| Operator security review before merge | Pending operator review |
| Reviewed PR, merge, CI and issue evidence | Not performed; this task leaves an uncommitted working tree |

Existing assertion text changes in `services/app/tests/it/plugins.rs`:
`approval_is_refused_when_the_configuration_changes_after_the_review` now expects
"External Plugins activation has expired" instead of the combined missing/expired
message. `installed_status_names_the_specific_problem`
uses "Paused: activation expired" instead of "Paused: activation expired or missing".
Only those two existing expected text values change for the new state distinction.

## Change map

| Files | Change |
|---|---|
| `ee/services/plugins/src/{lib,http,runtime}.rs`, new `receipt.rs` | Receipt boundary and route, fixed audit decisions, separate missing/expired states, Runtime file verification and atomic install |
| `ee/services/plugins/tests/it/main.rs`, new `receipt.rs` | Existing binary gains receipt tests. Backup stages an installer-written receipt. Existing doubles gain the boundary method. |
| `services/app/src/licence.rs` | Two module methods, the existing HTTP agent and credential, redacted receipt Debug |
| `services/app/src/main.rs` | Initialise the navigation flag. Allow licence delivery with plugins without plan admission. |
| `services/app/src/router/plugins.rs` | Activation and fetch forms, ordered checks, recovery messages, observed activation state |
| `services/app/src/router/plugin_pages.rs`, `router.rs` | Missing receipt renders Page not found; learned state controls navigation |
| `services/app/tests/it/{main,plugins,plugin_pages}.rs` | Extend test doubles and route guards; reuse the real-service harness; two text expectations listed above |
| New `services/app/tests/it/plugin_activation.rs`, `plugin-activation-receipts.json` | Activation, renewal, recovery, privacy, navigation and HTTP contract tests; own synthetic signed fixtures |
| `docs/progress/external-plugins-{service,admin,staff}.md`, this file | Correct activation instructions and limits; record the gate evidence |

## Check results (2026-12-23)

All Cargo builds used the requested target directory, `--locked` and `--offline`.
Formatting used `CARGO_NET_OFFLINE=true` because `cargo fmt` does not accept those
build flags. No test was removed, weakened or newly ignored.

| Command | Result |
|---|---|
| `cargo fmt --all --check` | Passed |
| `cargo clippy -p linchpin-app -p linchpin-plugins-service --all-targets -- -D warnings` | Passed; Cargo still reports the existing capture-mcp manifest warning |
| `cargo test -p linchpin-app -p linchpin-plugins-service --no-fail-fast` | 379 passed; 8 socket failures below; 2 existing ignored tests |
| `cargo test -p linchpin-plugins-service` | Standalone build succeeded; 45 passed; 2 socket failures below; 2 existing ignored tests |
| `cargo test -p linchpin-plugins-service --test it backup_restore_preserves_approvals_keys_and_receipt -- --ignored --exact` | Passed: 1 test. Go ran with local toolchain, offline module lookup and its cache in the requested scratch target. |
| `git diff --check` | Passed |

The new tests have 27 passes and 2 socket failures. All eight full-run failures
occur at loopback `TcpListener::bind`, with `PermissionDenied: Operation not
permitted`. No failing test was changed to work around the sandbox:

- `people::tests::management_request_exchanges_current_session_and_forwards_only_delegated_bearer`
- `people::tests::sender_list_follows_pages_and_accepts_unlinked_rows`
- `a_refused_connection_is_not_sent`
- `a_reply_at_the_shared_list_bound_passes_and_one_byte_over_is_refused`
- `plugin_pages::activation::module_http_request_bodies_use_the_credential_not_its_hash`
- `plugin_pages::activation::module_http_failures_are_redacted_and_map_the_authority_statuses`
- `joined_management_api_projection_canlii_reader_and_expiry`
- `second_process_start_is_refused_before_it_touches_key_files`

An elevated offline rerun was requested. The tool refused it with
`approval request failed`. The HTTP client contract tests therefore remain
unverified at runtime. The existing Docker test stayed ignored. The existing
Go backup test stayed ignored in the normal suite and passed in its explicit run.

Not checked: real Auth/TLS, browser keyboard use, native Windows durability,
GitHub duplicate searches or remote CI. The requested offline scope prevented
fetching the absent `standards/accessibility.md`; the new forms follow the
existing native HTML controls and focus styles. Operator security review,
PR review, merge and CI remain pending. No commit, push, branch change, stash,
external connection, real key or environment file was used.
