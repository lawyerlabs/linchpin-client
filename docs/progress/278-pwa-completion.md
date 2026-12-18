# #278 and #273 completion tracker

## Ownership and base

This batch owns #278 implementation and the remaining integration/acceptance work for parent #273. The parent has five closed children; #278 and #280 remain open. Target: `linchpin-apps-dev`. PR #339 is the delegated-session identity prerequisite. Both its local branch and the batch were rebased onto `origin/linchpin-apps-dev` at `7343508e6`; no remote was pushed or rewritten.

The later self-owned submission decision supersedes older spec language about colleague sends: `sign.submission.send/read` require the session subject as owner in every phase. Draft member links remain supported by Auth. No Go `serveStaff` owner-hint changes are in scope.

## Execution scaffold

| Slice | Existing seam / files | Required proof | Status |
|---|---|---|---|
| Rebased baseline | PR #339, Auth client/server, batch | Preserve identity patch once; clean rebase; focused Rust and full Signing Go tests | Rebase complete; focused client/staff-web and Go suites passed |
| Secure submission relay | `crates/auth-client/src/admission.rs`, staff-web `router/sign.rs`, `config.rs`, `main.rs`, `firm_sign.rs` | Session-derived self identity; matching admission/effect/disclosure; no forwarded browser credentials or signing links disclosed to browser | Implemented with route tests and independent server review; denial-before-reservation and legacy config findings fixed |
| Durable Send/recovery | `sign_drafts.rs`, staff-web Sign routes | Encrypted intent; status-only recovery; 30-day retention; accept before removing source PDF | Implemented; synthetic restart, lost acceptance, and no-repeat tests passed |
| Draft API and preparation | Existing encrypted draft store and Auth `sign.draft.*` policy | Create/save/read/list/delete; owner and actor; no firm upload before Send | Implemented; browser exposes self drafts, server checks named colleague draft access with Auth member links; submission operations remain self-owned |
| Firm mail lifecycle | `crates/sendmail`, firm recipient/link transport, encrypted delivery markers | Distinguish signing from local-MTA acceptance; write mailbox-slot marker before delivery; no repeat or bearer persist | Initial invitations implemented and tested with fake mail. Multi-recipient sequential Send and completion delivery remain unavailable, rather than stranding later signers or guessing at artifacts |
| Browser journey | `sign-module/src/dom.rs`, pure Rust flow, workspace markup | Prepare, save, review, explicitly Send, recover, and lock on session loss | Implemented. Linux Chrome and Windows Edge tab rehearsed with actual WASM and stubs; accepted records reopen without the deleted PDF |
| Direct firm crash proof | Signing firm handler and tests | Persisted unfinished request survives restart as unknown; read/replay performs zero provider calls; abandoned acceptance and quota refusal preserve dispatch count | Integrated at `eb54f445c`; synthetic Go suite passed in worker checkout |
| Synthetic acceptance | Browser harness, real staff-web and direct Signing suites | Complete send; quota refusal; lost response recovery; durable unknown block; direct-request equivalence | [Linux browser with API stubs](2026-12-15-278-sign-browser-synthetic.md), [Windows browser tab with API stubs](2026-12-15-280-sign-edge-tab.md), [real staff-web Chrome run with TLS and a fake MTA](2026-12-15-278-sign-real-staff-browser.md), plus direct Signing Go and staff-web integration tests |
| Parent integration and #280 | Shell/session/update behavior, supported Windows Edge deployment | One sign-in, Admin/Sign/Share, switching/restart/sign-out/revocation, outage, files, keyboard/screen reader, enlarged text, safe updates; tab and installed app | [Earlier installed-PWA evidence and remaining matrix](2026-12-15-280-windows-edge-acceptance-plan.md). New Sign tab and [guided installed Sign recovery](2026-12-15-280-installed-sign-rehearsal.md) passed. Full accessibility and integrated Windows matrix remain open |
| Final verification/review | Repository Cargo wrapper, WASM checks, Go suite | Record only executed checks; complete-batch review; secret/artifact hygiene | Focused checks, workspace Clippy and workspace tests passed; final publication review not yet open |

## Explicit blockers and gates

- Completed signed-PDF/audit/certificate retrieval and completed-delivery email remain blocked on a verified artifact response contract for pinned Documenso v2.22.0. Local OpenAPI evidence alone is insufficient provenance. Do not guess routes or treat this portion as delivered.
- Owner `Reply-To` comes from the Auth-only Sign session profile, not a browser-supplied address. Roll out compatible Auth and staff-web together.
- Firm-only delivery readiness and tenant-bound link lookup are integrated at `8a8de4dd9`; focused and full Go checks passed in the worker checkout. Provider `sendStatus` is not evidence of a signature; automatic next-signer delivery requires a separately verified signing-status contract.
- No live provider, SMTP, real recipient, client document, production credential, deployment, publication, push, or issue closure is authorized by this tracker.
- Windows Edge installation and screen-reader acceptance require the actual supported environment. Linux tests do not substitute for that gate.
- This batch qualifies the hosted firm-service path only. The older loopback delegated-token `serveStaff` path does not supply an owner target and must not be rolled out with the new self-owner policy as if that path were qualified. It needs a separate compatibility decision; the batch does not alter that listener.

## Verification recorded

Before new relay code:

- `scripts/cargo-local.sh test -p linchpin-auth-client -p linchpin-staff-web --locked`: passed.
- `go test -count=1 ./...` in `services/signing`: passed.

First relay implementation:

- `scripts/cargo-local.sh test -p linchpin-staff-web --test it sign_relay --locked`: four passed after initial compilation failures.
- `scripts/cargo-local.sh fmt --all`: ran.
- `scripts/cargo-local.sh clippy -p linchpin-auth-client -p linchpin-staff-web --all-targets --locked -- -D warnings`: passed.
- `scripts/cargo-local.sh test -p linchpin-auth-client -p linchpin-staff-web --locked`: passed (7 client unit, 8 client integration, 5 staff-web unit, 79 staff-web integration).

Later integration: the focused Auth/client/staff-web/sendmail tests and all-target Clippy passed, as did the `linchpin-share-workflow` and `linchpin-sign --lib` WASM checks. The browser worker passed native Sign module tests, native and WASM Clippy, and a WASM check after the accepted-reopen fix. The Windows tab and installed Sign results are recorded separately. `scripts/cargo-local.sh clippy --workspace --all-targets --locked -- -D warnings` and `scripts/cargo-local.sh test --workspace --locked` passed. The guided installed Sign run does not close the full #280 matrix.
