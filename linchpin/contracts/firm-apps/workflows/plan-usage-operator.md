# Configure Plan & usage in a test deployment

This procedure is for the local-receipt integration path. For the current firm-stack model, see [ADR 0015](../../../../docs/adr/linchpin/0015-firm-container-stack.md) and [ADR 0016](../../../../docs/adr/linchpin/0016-annual-licensing.md).

Use the [Plan & usage contract](plan-usage-proposed.md) for the receipt format,
allowance policy and restore requirements. This procedure describes the local
integration candidates.

1. Operations generates one random deployment UUID. Configure that UUID on
   Sign and Share and retain it with the installation's recovery records.
   Use a separate `lps_` installation ID for each product's Auth admission
   binding. Those IDs and the Auth issuer's `lpa_` ID are distinct from the
   commercial deployment UUID.
2. Initialize Auth with `auth-server installation init` and enable its
   admission endpoint with `auth-server serve --admission`. Mint one
   service credential per product using `auth-server admission credential`,
   with the matching product installation ID and audience
   (`linchpin:sign:management` or `linchpin:share:management`). Keep each
   credential in its own operator-owned private file. The admission registry
   has separate read and activation operations. Both currently require an
   active firm administrator under ADR 0013 policy v1.
3. Supply Sign's `SIGNING_PLAN_DEPLOYMENT_ID` and
   `SIGNING_PLAN_TRUSTED_KEYS`, then run the signing service binary with
   `plan-provision` against an empty private state directory. Supply Share's
   `--plan-config` on startup and run
   `share-server admin --db FILE plan provision DEPLOYMENT_ID` on the new
   database. For Share Compose, place the plan configuration in the state
   volume and set `SHARE_PLAN_CONFIG=/state/plan.json`. Keep this file with
   the installation record on recovery. Without a verified binding and
   ledger, Share serves existing recipient access and refuses new publication.
   Reconcile existing unaccounted history before provisioning. Sign treats
   a legacy `uncertain-sends.json` file as evidence of prior sends even if
   its list is empty. Share checks existing publications and tombstones.
   Keep each service's plan and accounting state in the same backup.
4. Set `SIGNING_PLAN_MANAGEMENT_CONFIG` and Share's
   `--plan-management-config` to separate JSON files. Each takes
   `auth_origin` (a trusted HTTPS origin), `auth_installation_id`,
   `product_installation_id`, and `service_credential_file`. Share also
   needs a literal loopback `listen` address. Route each product's
   `/manage/v1/plan` and `/manage/v1/plan/activation` only on the private TLS
   edge. For a direct loopback upstream, run the management listener and
   private edge in the same network namespace. Share must also be able to
   reach the private Auth origin over verified HTTPS.
   The public Compose proxy only routes to Share's recipient and sender
   listener. Keep plan management off that proxy.
5. Configure Admin with the private product origins and expected Auth issuer.
   Read each product's status independently. Replace a receipt per product
   and refresh its status after an interrupted activation. A lost response
   does not imply either activation or failure.

   **Note (2026-12-26):** Native Admin is removed
   ([ADR 0028](../../../../docs/adr/linchpin/0028-browser-only-staff-app.md)). Read status
   and activate receipts in the browser application.

The private product routes use staff delegation from Auth. Service
credentials stay between each product and Auth. The product's transactional
store or state lease owns activation and accounting. Preserve the accepted
Sign journal, uncertain-send state, Share database and receipts when restoring.
Treat a restore with missing or unverifiable accounting as a reconciliation
case. A complete older snapshot cannot prove by itself that no later actions
were accepted.
