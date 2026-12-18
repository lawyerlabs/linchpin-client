# Share completion audit

Source baseline: `17d84dcc6c6568797d285d17a40bd2884b709dbc`, fetched `origin/linchpin-apps-dev` after stage 7 merged. This record qualifies private deployment scope, not public release or production/client-data use.

## Requirements and evidence

| Requirement | Evidence and result |
| --- | --- |
| Contract, crypto/workflow and wire format (steps 1–2) | `linchpin/contracts/firm-apps/workflows/share-v1.md`, `crates/share-workflow`; stage 6 core/WASM evidence. Existing vectors cover complete Share wire bytes; the missing named primitive checks are addressed separately in `docs/progress/2026-12-14-share-published-vectors.md` (test-only qualification PR). |
| Storage, sender/public APIs, enrolment/admin, sweeper (step 3) | `services/share/tests/it/{sender,public,session,admin,logging,loopback}.rs`; 149 Share/182 workspace tests in stage 6. Stage 7 proves actual sweeper, admin changes, proxy boundary and real storage/recovery. |
| Reviewed CLI, rooted recipient writes, retry/idempotency, runtime device credentials (step 4) | Merged #195/#202, `crates/share-client/tests/it/{device,share}.rs`, CLI tests, actual CLI/browser/native end-to-end. MCP intentionally deferred; default build truthfully refuses MCP. |
| Rust/WASM recipient viewer (step 5) | Merged #196, release viewer build, browser light/dark/mobile-proxy flows, zero tested axe violations, exact downloads, wrong password and replay refusal. Physical-phone timing and human screen-reader test explicitly deferred. |
| Unified native UI, command dispatch and worker IO (step 6) | Merged #197; controller dispatch and bounded worker inspected. Latest integration source rebuilt and native keyboard/review/upload/clipboard/recipient/receipt acceptance rerun successfully, as below. |
| Operations runbook and authorized synthetic deployment (step 7) | Merged #210, `docs/operations/share.md`, pinned Compose/Caddy, full isolated private-CA HTTPS harness run-7 exit 0. Recovery preserves consumed/revoked state; exact schema-2 rollback/upgrade and future-schema refusal passed. |
| No hardcoded operational tokens | Client uses runtime owner-only credential file with no built-in server/token; service obtains random tokens from `os_random`; secrets hidden from Debug and wiped on drop. Production-path review and credential-pattern scan found no operational credentials. Original synthetic fixture values and public numerical test vectors are not operational credentials. |
| Independent review followed by root fixes | Implementation GLM reviews and Stage 7 Sonnet rotating review completed; findings fixed by root. Broader optional completion audit hit a context limit and is not counted as a completed review. |

## Current Linux native proof

Share app, CLI/client, workflow core, service and viewer production source have no difference from the qualified stage 6 source `da70a6d906b5b43aa1b703a6370b3a2f8bf2e9b8`. Shared workspace/theme changed, so the native acceptance was repeated rather than relying only on old screenshots.

```sh
CARGO_TARGET_DIR=/mnt/sata/linchpin-share-acceptance-target /home/romeshh/.cargo/bin/cargo build --release --locked -p linchpin-share -p linchpin-share-cli -p linchpin-share-server
python3 scripts/test-share-native.py --bin-dir /mnt/sata/linchpin-share-acceptance-target/release --viewer-dir /mnt/sata/linchpin-share-acceptance/viewer-assets --evidence /mnt/sata/linchpin-share-acceptance/native-completion-audit
```

Both exited 0. The current app integration binary also passed all 11 tests with `cargo test --release --locked -p linchpin-share --test it`, using the same target directory; this includes the 200% narrow-layout draft retention/discard test and worker recovery test. Native results prove keyboard round trip, actual OS clipboard link/password, read receipt and uncopied-link guard. Original synthetic fixture only. Screenshots were read with their matching AT-SPI trees; this remains distinct from the deferred human screen-reader pass. Build used the supported default Inter fallback without optional `CRAFT_FONTS_DIR`; no Geist-font rendering claim is made by this run.

| Artifact | SHA256 |
| --- | --- |
| `linchpin-share` | `e0a84ae06961978fc131fbebda55b30dc161a0f66c6bea25de0c272b2cb53a82` |
| `share-cli` | `04ac3f19aa32a195aca4f6cc0eab1e0e9ebb611f2418a74197494b30de184a68` |
| `share-server` | `ffee22e11afbc941046919bfe1f08610e18d0a18616e888604ec7bdf2680a620` |

## Existing platform evidence; no new Windows run

Existing [manual run 49207076608, attempt 2](https://github.com/lawyerlabs/linchpin-dev/actions/runs/49207076608), source `e6076a7bbd2b36fe87144c5e9956803f42019f49`, was read through GitHub job metadata only. macOS completed successfully. Windows `Check selected product` succeeded; cancellation affected `Post Restore compiled dependencies`, so the Windows job/workflow remains cancelled. This proves that selected build/test step passed on that source; it does not prove whole-workflow success or a native Windows/macOS GUI session. Windows work is stopped by the operator; no run was triggered or retried.

## Scope limits

MCP, physical-phone timing and human screen-reader qualification remain intentionally deferred. Public-release naming/trademark qualification, signed installers, public DNS/ACME issuance, production deployment and client-data use are outside this completed private deployment scope and are not claimed. The epic is not closed or relabelled by this audit.
