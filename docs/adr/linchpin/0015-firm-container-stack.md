# ADR 0015: Firm container stack with a Linchpin-operated API

**Status:** Accepted by the operator on 2026-12-15. Partially implemented. The authority enrolment and credential check, mail relay, and signing firm mode have landed. The complete installer, staff-web Sign integration and firm stack remain open. Auth,
Sign and Share owner review applies to each implementing change.

**External Plugins amendment (lawyerlabs/linchpin-ops#64):** Operator approved on 2026-12-22. See the amendment at the end of this record.

**Draft amendment (lawyerlabs/linchpin-ops#80):** Accepted by the operator on 2026-12-22. See [ADR 0026](0026-draft-app-plugin.md) decision 13 for the `draft` image role, and decision 7 for the backup.

**Engine amendment (lawyerlabs/linchpin-ops#122):** Accepted by the operator on 2026-12-24. Windows runs the stack with Docker Engine and Compose inside WSL. See the amendment at the end of this record.

**Setup amendment (lawyerlabs/linchpin-ops#122):** Accepted by the operator on 2026-12-24. Linchpin has no Windows program. Windows is only a host for WSL. The Compose guided setup replaces the setup app in Decision 8. See the amendment at the end of this record.

**Release amendment (lawyerlabs/linchpin-ops#122):** Accepted by the operator on 2026-12-26. Release schema 4 has no payloads. The Windows setup files (`setup`, `docs-msi`, `credential-store-provisioner`) stay in schema 3 only.

**Amended (2026-12-26):** [ADR 0023](0023-single-admin-console.md#amendment-one-mail-setting-for-each-firm-2026-12-26) makes the firm's mail server the sender of all mail from the guided stack. It replaces section 5 for that stack.

**Issues:** Epic #273 (internal).
Sign PWA #278 (internal).
Builds on [ADR 0012](0012-staff-sign-in-and-private-network.md),
[ADR 0013](0013-auth-service-admission.md) and
[ADR 0014](0014-staff-browser-access.md). Amends ADR 0013 and ADR 0014 for
Sign (Decision 4). Keeps [ADR 0008](0008-api-only-signing-licence-boundary.md)
unchanged. See the [ADR index](INDEX.md).

## Context

A firm must be able to sign and share without help from us. The person who
installs Linchpin is not technical. They install it from GitHub, at the
screen of the firm's always-on Windows PC. The operator requires a
containerized stack.

Evidence from `linchpin-apps-dev` at `454aacc96`:

- `staff-web` serves the installable PWA (manifest, service worker, offline
  shell), Admin plan activation and browser Share with in-page Rust/WASM
  encryption. `/app/sign` says Sign is not available in the browser yet
  (#278 is open).
- `deploy/staff-web/` runs host binaries behind `tailscale serve`.
  `deploy/share/compose.yaml` is a hardened container pattern for Share.
  Auth and `staff-web` have no container image.
- `staff-web` refuses a non-loopback listen address. Share's staff listener
  and `staff_origin` also require loopback.
- Auth sends mail through one configured sendmail-compatible executable
  (`email_delivery.executable`). The configuration holds no provider
  credentials.
- ADR 0008 states that Linchpin operates the signing provider. Firms do not
  run Documenso, and no installer, mirror or backup bundle may carry its
  binaries.
- The signing service checks each staff request against the firm's Auth
  (`/internal/v1/admission/check`). That only works when the signing
  service can reach the firm's Auth. In this design it cannot: the firm is
  not on our tailnet, and ADR 0012 §3 and §5 keep `/internal/*` off the
  internet.

## Decision

### 1. One container stack per firm

- One Compose project on the firm PC holds Auth, `staff-web`, Share, a
  one-time init container, a backup container and Tailscale sidecars.
- Auth, `staff-web` and Share join the network namespace of the staff
  Tailscale sidecar (`network_mode: service:…`). Loopback addresses stay
  valid, so the loopback checks above stay unchanged.
- The stack publishes no host ports.
- Images are pinned by digest. Containers run as a non-root user with the
  hardening from `deploy/share/compose.yaml` (read-only root, no new
  privileges, all capabilities dropped).
- Compose stays portable, so the same stack can later run on a Docker
  engine without Docker Desktop, or on Linux.

### 2. The firm owns its tailnet

- The firm creates and owns its Tailscale account. Linchpin is not on it.
- Staff reach the staff origin over the firm tailnet, as ADR 0014
  Decision 1 says. Staff install the PWA from Edge or Chrome. Staff devices
  need no Docker.

### 3. Share recipients reach a separate public node through Funnel

- A second Tailscale sidecar, with its own node name, serves the Share
  public recipient listener through Tailscale Funnel. It serves only the
  recipient routes (`/s/{id}`, `/v1/shares/*`, `/assets/*`).
- The public node has a different hostname from the staff origin. Reason:
  browsers send cookies to every port of a host. A Funnel port on the staff
  hostname would receive `__Host-auth-session`. A separate hostname keeps
  ADR 0014's rule that recipient routes are never served on the staff
  origin.
- Share's public listener binds only the stack's internal Compose network
  address, which the public sidecar reaches. It never binds `0.0.0.0`, so
  the staff tailnet address does not serve recipient routes. Share's public
  `--listen` already accepts a non-loopback address; its private listeners
  stay on loopback. `--trusted-proxy` names only the public sidecar.
- The firm must allow Funnel in its tailnet policy. The setup app guides
  this step.
- Not verified: which Tailscale plan a firm needs for two nodes plus
  Funnel, and Funnel's bandwidth limits. Check before release.

### 4. Sign goes through a Linchpin-operated API (relay)

Linchpin runs one internet-facing service, the **Linchpin API**. Each firm's stack calls
it over outbound HTTPS. It never calls a firm. The Linchpin API is not one
new program. It is the existing hosted licensing authority plus a multi-tenant
signing service.

- **Firm credential.** The firm credential is the existing annual licence
  fetch credential (#311): the deployment UUID plus a 32-byte random
  credential that `staff-web` creates once. The licensing authority stores
  only its SHA-256 digest and is the single place that checks and revokes
  it.
- **Enrolment is separate from buying.** The setup app enrols the
  deployment with the licensing authority, which records the credential
  digest with Free status. Buying later attaches a grant to that same
  enrolment (ADR 0016). So:
  - an enrolled firm with no grant, or an expired grant, uses Sign, mail and
    updates at Free limits;
  - an active grant removes only the Free caps (ADR 0016 Decision 1);
  - a revoked enrolment refuses the credential on every online service on
    the next call. Revocation does not reach an offline product; a receipt
    still lapses at its expiry (ADR 0016).
- **Enrolment abuse control.** Enrolment needs no code from Linchpin.
  The authority rate-limits enrolment per source address and globally, and
  limits mail and Sign sends per firm. One-time setup codes were rejected:
  each install would need Linchpin.
- **Sign request.**
  1. `staff-web` checks the request against the firm's Auth admission
     (operation `sign.submission.send` or `sign.submission.read`, audience
     `linchpin:sign:staff`), on loopback.
  2. If Auth allows it, `staff-web` sends the request to the Linchpin API
     with the firm credential and the Auth user ID. The user ID is the firm
     stack's assertion, not proof; the Linchpin API records it only for the
     firm's own audit.
  3. The signing service checks the firm credential with the licensing
     authority, which answers with the firm's plan (Free, or Paid until a
     date). The signing service applies that plan's send allowance and uses
     the firm's own Documenso team.
  4. `staff-web` gets status by polling the Linchpin API.
- **Trust.** The Linchpin API trusts the firm stack for the user decision.
  It trusts nobody for the firm decision: the credential limits any misuse
  to that firm's allowance and Documenso team.
- **Amendment to ADR 0013/0014 for Sign only.** For the
  `linchpin:sign:staff` audience, the firm's `staff-web` makes the
  admission check in place of the product, because the product cannot reach
  Auth. Share and management audiences keep the ADR 0013 path unchanged.
- **One multi-tenant signing service.** One process serves every firm. It
  maps each deployment to its Documenso team, its uncertain-send journal and
  its allowance. One firm's state, journal or uncertain send never blocks or
  reaches another firm.
- **Allowance.** The signing service counts accepted sends per firm. Free
  allows ten per UTC calendar month (ADR 0016 Decision 1). Paid removes the cap.
  The plan comes from the licensing authority on each check, so Sign in firm
  mode stores no receipt. Admin's Sign plan status becomes a read that
  `staff-web` relays from the Linchpin API. Share keeps its local receipt
  (ADR 0016 Decision 8).
- **Signer links** go to the public signer pages that Linchpin hosts
  (ADR 0012 §7).
- Documenso stays a separately deployed service that only Linchpin
  operates (ADR 0008).

### 5. Sign-in email relays through the Linchpin API (first release)

- The firm image ships a small sendmail-compatible relay program in
  Auth's `email_delivery.executable` slot. It posts each message to the
  licensing authority with the firm credential. The authority already sends
  mail through a transactional provider (Brevo SMTP) with rate limits.
- Mail needs an enrolment that is not revoked, Free or Paid. Mail is not
  a paid feature.
- The relay endpoint accepts only Auth's three fixed message types (sign-in
  code, new sign-in, new device signed in), so it is not an open relay. It
  logs no address, code or message body.
- Sign-in codes pass through Linchpin. A code only works on the firm
  tailnet, which Linchpin cannot reach.
- A firm can later use its own mail by changing that one setting. Auth
  does not change.

### 6. Backups go to a local folder; off-site is out of scope

- The backup container makes one nightly encrypted archive of Auth data,
  Share data and stack secrets (Tailscale state, firm credential).
- The encryption key is held only by the firm. The setup app shows it once
  for the user to print or save. The stack accepts no real data until the
  user confirms they saved it.
- One copy goes to a local folder that the user picks (USB drive or network
  share).
- The off-site copy is out of scope for the Linchpin API. It may become a
  separate plugin, decided later. Until then a firm has local backups only,
  and the setup app says so.
- Every archive is restored into a scratch copy and checked. The scratch
  copy never starts Tailscale or calls the Linchpin API. The setup app
  shows the date of the last verified backup, and warns when it is old or
  missing.
- Before real client data goes in, the firm must complete one manual
  restore on other hardware. During that drill the original stays offline,
  because the restored copy carries the same deployment ID, credential and
  Tailscale identity. A restore kept alongside the original must be made a
  clone: a new deployment ID, a new enrolment and a new Tailscale node
  (ADR 0016 Consequences).
- The operator approved the archive prerequisites: `filippo.io/age` v1.4.0 with
  X25519 recipients and a versioned, authenticated archive. The backup key is
  never written into the archive or the backup tree, and the archive is written
  only to a protected offline local stage. This is recorded at the fixture level
  in `deploy/firm/backup/`; production readiness still waits for the manual
  restore drill on other hardware (above). No live quiescence, production key
  custody, scheduled backup, Windows durability or restore qualification is
  claimed here.

### 7. Updates

- The Linchpin API publishes the approved version and its release type.
- Nothing installs automatically until images are signed and the stack
  verifies the signature before it runs an image. Until then every update,
  security releases included, waits for one click.
- `GET /v1/firm/release` authenticates the enrolled firm and serves only a
  pre-signed manifest: product, release ID and monotonic revision, security or
  feature type, state, and the fixed stack roles pinned to GHCR SHA-256 image
  references. The setup app verifies it using its embedded rotating public-key
  keyring; an unavailable, invalid, or withdrawn manifest blocks a new update,
  never a current verified stack.
- The firm-local manifest is schema 2. Its ordered image roles are
  `staff-web`, `auth`, `share`, `init`, `backup`, and `tailscale`. Both
  Tailscale nodes use the same verified image digest with separate state.
  Hosted Signing and Documenso are not firm-local images. The existing
  schema 1 remains verifiable for compatibility but is not a firm-stack
  installation plan. Do not select a schema 2 envelope for the feed until
  the setup verifier and stack artifact can consume it.
- The first installer release requires explicit firm-admin approval for all
  updates; automatic/staged security rollout and offline update bundles are
  deferred.
- **Feature releases** wait for one click in the setup app.
- Every update runs: backup, update, health check, rollback on failure.
- The Linchpin API can stop a release.

### 8. A setup app hides Docker and Tailscale

> Replaced on 2026-12-24 by the setup amendment at the end of this record.

The setup app runs on the firm PC. It installs or checks the container
engine, signs in to Tailscale, enrols with the Linchpin API (Free status), saves the
backup key, starts the stack and shows status, backups and updates.

## Considered options

Sign without Linchpin on the firm tailnet:

- **A. Firm checks, then relays with a firm credential (chosen).** Smallest
  change. The code paths already exist. No new cryptography.
- **B. Auth signs a short-lived pass that the Linchpin API verifies.** It
  binds each pass to one PDF, but ADR 0013 rejected offline verification
  because revocation waits for expiry. The firm PC holds the signing key in
  both A and B, so B adds little protection against a compromised firm PC.
  Deferred. PDF-hash binding can be added to A later.
- **C. Expose Auth admission through Funnel.** Rejected. It puts internal
  routes on the internet (ADR 0012 §3, §5).
- **D. A firm-held tunnel that Linchpin queries through.** Rejected.
  Complex, and a dropped connection breaks Sign.

Other choices:

- **Each firm runs Documenso.** Rejected by ADR 0008 Decision 3.
- **Firm SMTP or a firm-owned email provider account.** Deferred. Too hard
  for the person who installs it.
- **Off-site backup in the Linchpin API.** Deferred. Local copies do not
  survive fire or ransomware, so off-site storage is still needed. It may
  ship as a separate plugin.
- **Signing process per firm.** Rejected. Less code change, but one
  container, Documenso token and state directory per firm to operate.
- **Fully automatic or fully manual updates.** Rejected. Automatic updates
  send a bad feature release to every firm at once. Manual updates leave
  firms without security fixes.

## Consequences

- The Linchpin API reuses the licensing authority's credential store, SMTP
  and deployment. New work: enrolment with Free status, a credential check
  other services can call that returns the plan, revocation that applies to
  online services on the next call, the mail relay endpoint, a
  firm-credential mode and multi-tenancy in the signing service, and release
  control. Multi-tenancy is the largest piece: today the signing service has
  one Documenso team, one journal, one allowance and one state lock.
- Linchpin becomes a dependency for Sign, staff sign-in email and updates.
  Share for existing staff keeps working when the Linchpin API is down. A
  new sign-in code cannot be sent while it is down.
- Privacy: Linchpin processes firm data on the firm's behalf (PIPEDA). Sign
  documents and signer details pass through the signing service and
  Documenso; sign-in email carries staff addresses and codes. Firms need a
  processor statement before real client data goes in. Share content never
  reaches Linchpin.
- Rate limits on the licensing authority and signing service are
  per process. They hold only while each runs as one instance; scaling out
  needs shared limits.
- #278 still blocks "firms can sign".
- Docker Desktop risks: the stack stays down after a reboot until someone
  signs in to Windows; Docker Desktop reset options delete volumes; its
  licence is free only below 250 employees and US$10M revenue. The setup
  app must cover these, or a later release must move to an engine without
  Docker Desktop.
- The LawyerLabs development repository is private, and this branch must not be pushed
  to a public repository. Firms cannot download from it. Publishing images
  and the setup app needs a separately authorized public release location.
- Tests must show: no host ports; the staff origin answers only tailnet
  peers; the public node serves only recipient routes; the signing service
  and mail relay refuse a revoked enrolment; an expired grant falls back to
  Free; one firm cannot read or block another firm's submissions; a
  restore from the local copy works.

## Not decided here

- The exact wire format of the enrolment call and of the plan answer from
  the credential check. This ADR settles the tenancy that ADR 0008 left
  open: one multi-tenant signing service.
- Off-site backup (possibly a separate plugin).
- How the Linchpin API checks Auth's effect-phase decision for Sign, which
  the Linchpin API cannot ask Auth for.
- The archive format and encryption library are settled for the prerequisite
  (`filippo.io/age` v1.4.0 with X25519 recipients, §6), but production key
  custody, scheduling and the second-hardware restore qualification remain
  open.
- How images are signed and verified.
- The setup app's technology and how it is signed for Windows.
- Whether a firm can run without the Linchpin API (Share only).

## Amendment for lawyerlabs/linchpin-ops#64: firm plugin service boundary and release role

**Status:** Operator approved on 2026-12-22. Implementation is downstream. It adds no image, Compose file, installer behavior or authority feed change.

### Runner and plugin backend isolation

- **Host-only runner, no listener.** The plugin runner is a host-side component with no network listener. It owns the only container-engine access used to manage plugin backends. No container in the firm stack or a plugin project receives the container-engine socket, API endpoint or credentials. The runner reads desired state over a host-local control path and writes back status only. The control path requires platform qualification before one-click installation.
- **Separate Compose project.** Plugin backends run in a separate Compose project from the core firm-stack project, not as services added to the core stack. The runner independently verifies the approved manifest digest and the plugin's current firm-admin approval before creating, starting or replacing a backend; it does not trust a host request or manifest alone.
- **Container hardening.** Every plugin backend container runs as a non-root user with a read-only root filesystem, all Linux capabilities dropped, `no-new-privileges`, no host-published ports and explicit bounded resource limits (CPU, memory and process count). Only the plugin's own approved configuration and plugin-specific key material are mounted, read-only where possible. No host network, host PID or privileged mode is allowed.
- **Own internal network and allowlist egress.** Each plugin backend has its own internal network, isolated from Auth, the browser application, Share, the backup role and other plugins. It receives no inbound network listener reachable outside that boundary; the plugin service reaches only the approved backend endpoint. Outbound access is allowed only through an allowlist proxy that names the approved destination (for CanLII, only the approved CanLII API). No container gets direct general internet egress, host ports or container-engine access.
- **First CanLII backend path.** Before an automated runner exists, the first CanLII backend may be started separately by the operator on the firm host using the same approved manifest digest, firm-admin approval, per-plugin key mount, non-root/read-only/no-capabilities/no-new-privileges/no-host-ports/resource-limit and isolated-network-through-allowlist-proxy rules. The plugin service still enforces the module entitlement, current approval, access and explicit write confirmation. This is a documented operator-started path, not automatic installation, qualification or permission to expose an unapproved backend. The path and its exact commands need separate implementation review.

### Adding the plugin service to the signed firm release

Existing constraints inspected in the repository:

- `apps/firm-setup/src/release.rs` fixes `IMAGE_ROLES` to exactly six ordered roles — `app`, `auth`, `share`, `init`, `backup`, `tailscale` — for schemas 2 and 3. The normal configured verifier requires schema 3 (`MIN_SCHEMA = 3`), a signed `channel` and the exact three payload roles; schema 2 is accepted only by the synthetic Windows-pilot mode.
- Signature domains are version-bound (`linchpin-release-v2\0`, `linchpin-release-v3\0`). Role lists, counts and order are exact. The authority serves one configured pre-signed envelope, not parallel schema feeds.

Changing the schema-2 or schema-3 role list in place is not backward-compatible: existing verifiers reject a seventh role, and a new verifier requiring seven roles would reject existing six-role releases. Approved rollout:

1. Define a **schema 4** envelope with its own domain, `linchpin-release-v4\0`, reusing the schema-3 envelope shape, key selection, channel and payload rules and adding exactly one fixed ordered role `plugins` to the existing six (after the six existing roles). Keep schema 3 verification unchanged for existing releases and pilots.
2. Ship verifier and renderer support in a schema-3 `setup` payload first, so installed setups can verify both schema 3 and schema 4 while the authority continues serving a schema-3 release. Only after that setup is distributed should the authority's configured envelope move to schema-4 releases with the `plugins` role. Old setups continue running their verified schema-3 stack but will reject schema-4 updates, so the rollout must be monitored and may need capability-negotiated feed selection if old setups must keep receiving updates. Withdraw or roll back only to still-approved releases; a schema-3 rollback removes the plugin service, whose state remains governed by approval and backup policy.
3. The `plugins` image role runs only the firm plugin service. The runner remains a separate host component. No container from the plugin release is given container-engine access, and plugin backends remain in their separate Compose project. The downstream schema-4 implementation and release deployment require their own reviews.

## Amendment for lawyerlabs/linchpin-ops#122: Docker Engine and Compose inside WSL

**Status:** Accepted by the operator on 2026-12-24. The Linux part (`linchpin-stack`) is merged
([PR #270](https://github.com/lawyerlabs/linchpin-client/pull/270)). The Windows
restart test stays open.

### Decision

- On Windows, the firm stack runs with Docker Engine and Docker Compose inside a WSL 2 distribution. The stack is the same as on Linux.
- Install, update, health check and rollback run inside WSL. One Linux tool does these steps for both systems.
- The tool verifies the signed release and pins each image by digest before it changes the stack. This rule does not change.
- Windows keeps a small part. It installs WSL and Docker Engine, and starts the stack after a restart without a Windows sign-in. The setup amendment below makes this part a guide, not a program.
- New work does not use the `wslc.exe` start code. The synthetic Windows pilot stays until the new route replaces it.

This replaces Docker Desktop and `wslc.exe` as the engine on Windows. It also replaces the part of Decision 8 that gives the engine steps to a Windows program.

### Reasons

- `wslc.exe` has no Compose. Windows would need its own code to start, update and roll back each service. That code does not exist, and each new service would need more of it.
- With Docker Desktop, the stack stays down after a restart until a person signs in to Windows.
- One route for Linux and Windows needs one set of tests.

### Consequences

- Schema 4 releases do not need plugin service code in the Windows setup. The setup continues to refuse schema 4 until it uses the new route.
  **Note (2026-12-26):** `linchpin-stack` is that route. It accepts schema 4.
- The Windows part must be tested with a restart and no sign-in before a firm uses it. WSL can stop a distribution that has no active process, so this test must include some hours without use.
- The WSL virtual disk holds the firm data. The backup rules in Decision 6 and the [plugin key rules](../../operations/plugin-key-copies.md) apply to it.
- An update makes a data copy for rollback. This copy is on the same disk and does not replace the encrypted backup that Decision 7 requires before each update.
- The release feed does not change. A change needs separate operator approval.

## Amendment for lawyerlabs/linchpin-ops#122: no Windows program

**Status:** Accepted by the operator on 2026-12-24. Partly implemented: the Compose
guided setup exists (`deploy/compose/`). The old Windows setup code is not yet
removed.

### Decision

- Linchpin has no Windows program.
- Windows is only a host for WSL.
- The Compose guided setup replaces the setup app.

This replaces Decision 8. Where this record gives a task to the setup app, the task moves to the Compose guided setup. The task and its rules do not change.

### Consequences

- A guide tells the firm how to install WSL and Docker Engine, and how to start the stack after a Windows restart without a sign-in. It uses only functions of Windows and WSL.
- The restart test in the engine amendment stays necessary before a firm uses a Windows computer.
- The guided setup says to use Docker Desktop on Windows. Correct that guide when the WSL steps are tested.
- The old Windows setup code stays until the Compose guided setup replaces it. Then remove it in its own PR. This agrees with [ADR 0028](0028-browser-only-staff-app.md) decision 4.
- Staff can continue to use a browser on Windows.

## Amendment for lawyerlabs/linchpin-ops#196: CanLII backend in the stack

**Status:** Accepted by the operator on 2026-12-26.

### Decision

- The CanLII backend is a fixed service of the firm stack. It does not wait for the plugin runner.
- It is not in the network namespace of Auth, the app and Share. It has only an internal network, and only the proxy is also on that network. The two containers have limits for CPU, memory and processes.
- A proxy in the stack is its only way in and out. In: HTTPS from the plugin service. Out: TLS to `api.canlii.org`, which the proxy does not decrypt.
- Schema 4 of the signed release has a ninth image role, `canlii`. No schema 4 release was distributed, so the schema number does not change.

### Reasons

- Without a backend in the stack, a firm can approve the CanLII plugin but cannot use it.
- Linchpin builds and signs this backend. The plugin runner is for backends that a firm adds later.
- The backend holds the firm's plain-text CanLII key. A fault in it must not open Auth, client files or other internet hosts.

### Consequences

- Each firm stack runs two more small containers, also if the firm does not use CanLII.
- An update of the backend is a stack update.
- Docker puts the host on each bridge network. A service of the host that listens on all addresses is thus reachable from the backend. The firm must not open such services to Docker networks.

## Amendment for lawyerlabs/linchpin-ops#31: optional LegalX backend

**Status:** Proposed. The operator accepts it with the merge of the pull request.

### Decision

- The LegalX backend is not a fixed service. `compose.legalx.yaml` adds it, and the operator of a stack selects that file.
- It has the same limits as the CanLII backend: an internal network, a proxy that permits only `mcp.legalx.ca`, a token of its own and its own key folder in memory. The two backends cannot reach each other.
- The signed release has no image role for it. The operator sets the image address, with a digest.
- Setup adds the backend to the settings of the plugin service, and removes it when the file is not in the stack.

### Reasons

- The image is private and LegalX is paid. A fixed service would stop the start of each stack that cannot download the image.
- A public release must not need a registry account.

### Consequences

- The release signature does not cover this image. The digest in `.env` selects it.
- The operator updates it separately from the stack.
- A server needs a registry account with read access to download it.

## Amendment for lawyerlabs/linchpin-ops#137: apps with a separate download

**Status:** Proposed. **Date:** 2026-12-29.

### Decision

1. The signed release does not have Finance or the Register. Each one is a signed package with its own key, and
   `linchpin-stack` installs it.
2. Each app is its own Compose project. A package names only its image, command, data folders, memory and the
   Linchpin services that it calls. `linchpin-stack` writes the remaining settings, so a package cannot select a
   mount, a port, a network or a right.
3. The apps share one `internal` network with one Linchpin service, `app-gate`. Each app has its own gate. A gate
   passes only the connections that the package names.
4. The guided setup makes the network, the settings and the folders in advance. An installation thus restarts no
   Linchpin service.
5. A release update checks that each installed app supports the new release before a service stops.
6. An administrator can install an app from the staff app. The staff app downloads the packages and writes a
   request. The installer, `linchpin-stack serve`, runs on the server as a systemd service and installs the app.
   No container can control Docker.
7. The installer has no network. It accepts only the name of an app and the digests of the packages that the
   administrator approved. It checks the signature, the revision and the images itself.

### Consequences

- An app that fails to update goes back to its previous version and data, together with the apps that need it.
- The guided backup does not have the data of the apps.
- The network has the `isolated` gateway mode, so an app cannot reach a program of the computer. This needs Docker
  Engine 28. `linchpin-stack` already needs 28.1 to read one platform of an image.
- A staff app that an attacker controls can ask for a package. It can only get one that Linchpin signed, that is
  not older than the installed one, and that supports this release.
- The installer can control Docker, so it can control the server. It has the same rights as the person who
  installs a release. A firm that does not want it uses the commands.
