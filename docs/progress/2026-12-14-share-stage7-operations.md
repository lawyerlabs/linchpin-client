# Share stage 7: deployment and recovery rehearsal

Stage 7 adds the [operations runbook](../operations/share.md), hardened Compose/Caddy deployment assets and an opt-in disposable HTTPS acceptance harness. No application or CI behavior changed.

## Proven scope

Built current Linux CLI/server from `10826be2888441f23f6e1b6afccb91d92a6c3d8c`, the live `origin/linchpin-apps-dev` tip verified before this work and again before final qualification. Matching viewer assets came from the previously qualified unchanged Rust viewer/core source. No generated WASM/JS or binaries are committed.

Executed successfully:

```sh
python3 -u scripts/test-share-deployment.py \
  --bin-dir /mnt/sata/linchpin-share-acceptance-target/release \
  --viewer-dir /mnt/sata/linchpin-share-acceptance/viewer-assets \
  --rollback-server /mnt/sata/linchpin-share-stage7/bundles/rollback-baseline/bin/share-server \
  --runtime-dir /mnt/sata/linchpin-share-stage7/run-7
```

Exit 0. Runtime evidence remains outside Git at that runtime path. Screenshot and accessibility tree were reviewed together. Every result flag in `results.json` passed:

- Genuine HTTPS verification in Rust CLI and Chromium, unknown private CA rejection, HSTS and HTTP redirect. No insecure TLS flags.
- Original synthetic 9 MiB multipart attachment downloaded with exact SHA256, password/wrong-password behavior, literal note rendering, fragment removal and no fragment key in HTTP requests, read-once replay refusal and sender receipt.
- Exact proxy trust: forged forwarding values replaced; direct untrusted caller cannot evade IP limiting with forged forwarding values.
- Non-root backend UID 10001 and private state/database modes.
- Device revoke, forget/re-enrol, permanent sender disable.
- Actual scheduled service sweep: expired ciphertext state/tombstone, old audit-row retention and live limit reload.
- Stopped-service consistent full-state archive, writable offline restored-copy WAL recovery, integrity_check `ok`, schema 2, usable canary, consumed-share refusal and revoked-device refusal after restore.
- Exact schema-2 historical binary rollback followed by current upgrade, preserving current state and receipts; synthetic schema-3 copy refused by current binary.
- App/proxy logs checked in memory against synthetic codes, credentials, passwords, link keys and share IDs. No raw log evidence or runtime tokens committed.

## Exact artifacts and limits

Current server SHA256: `211d7faafebf5d0f8e36d0d3f27df26666755288614201956aefc9aac355b8a3`.

Historical server SHA256: `716eeb4d6f27745a55369accbeba6386c66239f68a77001dd4c58671cfe2fd83`, built from `c7819dd78`. This is a QA-only fixture, not an approved production rollback release. Only this exact schema-2 pair was rehearsed.

Production Caddy configuration validated with the pinned Caddy image in a network-none container. Python syntax and Compose validation passed. Current release binaries built successfully. The Rust suite was not repeated for this deployment/docs-only change; stage 6 has its separate validation checkpoint.

This is an actual isolated synthetic deployment, using a private CA trusted only inside disposable QA containers. Public DNS/ACME issuance, client data, public release and production operation are not claimed. The harness removed its own containers/networks and retained private bind-mounted evidence. All fixtures are original synthetic strings/bytes produced by the two committed scripts.

MCP, physical low-end-phone timing and human screen-reader qualification remain intentionally deferred. Windows work remains stopped; no new Windows run was started. No production RTO/RPO promise or arbitrary schema downgrade support is implied.

Independent read-only Sonnet rotating review via OpenCode `omnirouter/combo-claude-rotating` completed: no blocking findings or recommended changes across deployment security, proxy trust, recovery invariants, headers, logging and harness behavior. Root reviewed its conclusions and made the archive/extraction commands explicit. The review was scoped to deployment assets and relevant source, not a fresh complete cryptographic/credential audit. No GitHub checks were reported for this deployment/docs-only branch; local proof above is the validation basis.
