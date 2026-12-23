# External Plugins: full synthetic run

Issue: lawyerlabs/linchpin-ops#72. Operator steps: [canlii-operator-steps.md](canlii-operator-steps.md).

## What the run does

The tests are in `services/app/tests/it/plugin_full_run.rs`. All steps use the app's browser routes, except step 9. The run uses the real plugin service, the real receipt file, the real CanLII backend code and the shipped CanLII manifest. A local server takes the place of CanLII. All keys and cases are synthetic.

1. Without a receipt, the admin page shows "Not activated" and staff get "Page not found".
2. The administrator enters an activation code.
3. The administrator uploads the CanLII manifest. The review shows the digest, operations, inputs, key, link hosts and destination. Enable is refused before the approval.
4. The administrator approves and enables the version.
5. A staff member without access does not see the plugin and cannot call it.
6. The administrator gives access and saves a key.
7. The staff member opens the plugin. The CanLII server gets no request.
8. The staff member runs the case, statute and citation lookups. The CanLII server gets only the expected requests, with the saved key.
9. The test replaces the receipt file with an expired receipt. The plugin page shows a pause. A form that was open before is refused, and the CanLII server gets no request.
10. The administrator renews. The same key, approval and access work again.
11. The audit list has exactly the expected decisions, in order. It does not have the case ID or the statute ID.

Each response, the app log and the audit list are checked for the key, the code, the licence credential and the receipt.

## Criteria

| Criterion | Evidence |
|---|---|
| 2: one receipt flow, with no price in the software | `full_run_with_the_real_licensing_service`, run by hand (see below) |
| 16: backup and restore keep approvals and keys, and the receipt still verifies | `backup_restore_preserves_approvals_keys_and_receipt`, run by hand because it needs Go. See [external-plugins-backup.md](external-plugins-backup.md) |
| 21: activate, approve, add a key, give access, look up a case | `full_run_from_activation_to_a_canlii_lookup` |

## Run with the real licensing service

`full_run_with_the_real_licensing_service` is an ignored test. It does the same run with the app's real licence client and a local licensing service. That service cannot issue an expired receipt, so step 9 is not in this run.

1. Start the licensing service on a loopback address with a new database, a new signing seed and a new LM1 seed. Use synthetic values only.
2. Enrol one deployment with `POST /v1/firm/enrol`.
3. Issue two codes with `module issue-code <deployment> <days>`. The command has no price or payment argument.
4. Set these variables:

   | Variable | Value |
   |---|---|
   | `FULL_RUN_LICENCE_ORIGIN` | Address of the licensing service |
   | `FULL_RUN_DEPLOYMENT` | Deployment ID |
   | `FULL_RUN_CREDENTIAL_FILE` | File with the enrolment credential |
   | `FULL_RUN_CODE_FILE` | File with the two codes, one on each line |
   | `FULL_RUN_LM1_KEY_ID` | LM1 key ID |
   | `FULL_RUN_LM1_PUBLIC_KEY` | LM1 public key, unpadded base64url |

5. Run `cargo test --locked -p linchpin-app --test it full_run_with_the_real -- --ignored`.

Result on 2026-12-23: 1 passed. The database, the seeds and the codes were deleted after the run.

## Not proven

- Auth is a test double. Real Auth and TLS were not used.
- The app, the plugin service and the CanLII backend run in one test process. They were not run together as separate processes.
- The plugin service did not call the backend through Tailscale.
- There was no live CanLII call and no real key. Both need separate approval.
- The log check permits the key in one place: the address of a request to the local CanLII server. The CanLII backend is a separate program and has no logger. In the test it shares the process, and the HTTP library writes the full address at trace level.
