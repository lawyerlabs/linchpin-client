# Native Sign through deployment readiness

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

The owner corrected “Share” to **Sign** and requested completion through the
deployable endpoint, with no embedded production tokens. This is a work map for
that endpoint, not evidence of delivery. The active integration base is
`linchpin-apps-dev`; standalone native Sign is the first release. #105's separate
PDFCraft host gate stays open. Placement on an assumed-size page is permitted
with the explicit limitation notice.

## 1–2: local preparation, preview and placement

PR #200 merged into `linchpin-apps-dev` at `a9b4ab037` on 2026-12-14. It
contains ownership/recovery, PDF preview, versioned placement, review and service
coordinate mapping. Its exact-head Sign CI retry passed formatting, Clippy, tests
and WASM. This merged development work is not an accepted release.

## 3: confirmed native submission and durable recovery

#119/#108/#79 reuse the existing Go adapter. Preparation, local save/reopen,
review and cancel cause zero provider requests. Explicit confirmation binds an
immutable PDF/package, approved destination and caller to a durable request ID.
Recorded acceptance recovers without upload/distribution/counting again; genuinely
unknown results stay blocked, including through legacy routes. Missing, malformed
or unknown service block state is never permission to send.

All callers share five durably recorded accepts per deployment per UTC calendar
month. The owner selected the month in which provider acceptance is confirmed.
Use the real Rust client and Go handler/state against an original synthetic
provider for fresh-process and lost-response proof, plus native screenshots and
accessibility trees. The opt-in loopback credential is development-only and does
not qualify real-user Send.

## 4: qualified shared staff authentication and Sign adoption

Reuse the independently owned private identity pilot #180–186 and its accepted
ADR 0012. Existing work on `feat/auth-browser-pilot` is a dependency to review and
integrate through its owner, not permission to overwrite that active worktree.
Gate A covers bootstrap/browser membership/email code/passkeys and revocation.
Gate B covers the actual system-browser native flow, state/PKCE, one-time loopback
return, supported OS credential storage and revocation.

After both gates pass, #119 must adopt the verified active principal and enforce
Sign permission for every sensitive operation. No network header, app installation
or shared development token grants staff access. Service outage, refused sign-in
and disabled account remain distinct. Provider/team credentials stay server-side.
Security parameters owned by #181 require the recorded owner dispositions; this
work map does not select them. The owner kept Auth with its current owner; Sign
prepares adoption requirements in
`linchpin/contracts/sign/staff-authorization-requirements.md` without modifying
that worktree or implementing a substitute identity boundary.

## 5: complete the signing and custody journey

#120 owns per-recipient invitations/completion; #121 owns sender-only Requests
and direct-reference isolation; #122 owns signed-PDF plus audit-record retrieval,
verified filing and recovery from partial transfer. The configured authorized
filing destination must be visible before Send. “Accepted”, “completed” and
“filed” are separate verified states. No UI reports Filed until both artifacts
are verified in the firm repository. The owner clarified that permanent records
belong in the firm-controlled instance; provider storage or a sender-device
download alone is not that filing. Deployment path and retention remain separate
configuration and policy work.

#126 qualifies the actual separately obtained provider edition/image/licence,
team binding and payload/geometry behavior. #107 owns separately authorized
contained-mail invitation, signing and artifact proof through standalone Sign.
Recipient-only public routing must preserve ADR 0012 and exclude internal staff,
Auth, Admin and API routes. Mock passes do not satisfy live-provider gates.

## 6: installable, operable and verified deployment candidate

#203 owns a pinned supported Linux signing-stack recipe with private Auth/internal
routes, separate Documenso, protected runtime secrets and persistent state,
meaningful readiness checks, supervision, actual running revision verification,
backup/restore, upgrade and rollback. Rehearse against isolated synthetic state;
preserve recorded acceptance and uncertain markers, and refuse unsafe/corrupt
state or stale restores that could permit blind redispatch. Record unsupported
OS-crash/distributed cases explicitly.

Package the native app/service candidate with dependency notices, artifact hashes
and configuration/admin/recovery documentation. Qualify supported platforms only
where actually run. Follow the repository promotion procedure before any public
release or production change. #123 is the complete privacy/isolation/recovery and
artifact-custody acceptance gate; #8 retains the owner pilot go/no-go.

Deployment readiness here includes this operating proof; it is not redefined as
only a successful build or an inherited Share stage number. Installation on the
operator's machine, live credentials/mail/provider actions, public release and
production rollout are not implied by this map.

## Decisions and evidence still needed

- #181's detailed security parameters and current identity-pilot qualification.
- #79's accounting for operator-reconciled uncertain outcomes.
- #122/#203's temporary-copy retention, authorized repository contract and
  backup/restore/rollback disposition.
- #126/#107's provider qualification and explicit authorization for contained
  live-provider proof.
- Push/PR timing for later phases, release approval and #8 pilot acceptance.

Keep gates open when evidence is missing, indirect, failed or not run. Local
implementation work can continue without inferring approval for these decisions.
