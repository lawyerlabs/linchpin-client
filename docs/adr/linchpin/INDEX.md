# Linchpin architecture decisions

Start here for the Sign, Share, Admin and Auth integration branch. This index
consolidates the current reading of the decisions. Each numbered ADR keeps its
original rationale, links and approval scope. A newer decision takes precedence
only where it explicitly changes an earlier one. Acceptance records the design
decision. Implementation and release qualification are tracked separately.

| Topic | Governing decision | How to read earlier decisions |
| --- | --- | --- |
| Staff sign-in and private access | [0012 — Staff sign-in and private network](0012-staff-sign-in-and-private-network.md), [0014 — Staff browser access](0014-staff-browser-access.md) | 0012 governs sign-in. [0028](0028-browser-only-staff-app.md) retires its desktop flow. 0014 adds the PWA, shared browser session and private staff origin. [0015](0015-firm-container-stack.md) selects Tailscale for the firm stack. |
| Product authorization | [0013 — Auth admission](0013-auth-service-admission.md), [staff operation contract](../../../linchpin/contracts/firm-apps/staff-operations.md) | 0014 adds server-side browser delegation. 0015 decision 4 moves the Sign staff check to linchpin-web in firm mode. Share and management retain their product admission paths. |
| Staff PWA and public recipients | [0014 — Staff browser access](0014-staff-browser-access.md), [0015 — Firm container stack](0015-firm-container-stack.md) | 0014 governs browser sessions and in-page Share encryption. 0015 gives public Share recipients a separate hostname and defines the firm stack, backup, update and setup design. |
| Signing service | [0015 decision 4 — Linchpin API relay](0015-firm-container-stack.md#4-sign-goes-through-a-linchpin-operated-api-relay), [0008 — API-only provider boundary](0008-api-only-signing-licence-boundary.md), [0024 — Browser Sign lifecycle](0024-browser-sign-completion-lifecycle.md) | Firm mode replaces the per-firm signing process topology in [0003](0003-shared-signing-service.md). Its shared, provider-neutral service boundary still applies. 0008 remains in force. |
| Licensing and plan checks | [0016 — Annual licensing](0016-annual-licensing.md), [0029 — Licence sales](0029-licence-sales.md), [0015 decisions 4–5](0015-firm-container-stack.md#4-sign-goes-through-a-linchpin-operated-api-relay) | 0016 governs enrolment binding, LP2, renewal and authorization. Firm-mode Sign takes plan state from the authority on each firm check. Share retains its local receipt. Earlier plan/usage instructions describe the local integration path. 0029 amends 0016 decisions 1 and 5 for sales. |

The [workspace README](../../../README.md) summarizes what is on the branch.
The [host-binary linchpin-web runbook](../../../deploy/app/README.md) describes
the qualification setup. The complete firm-stack installer, recovery path
and browser Sign release still need qualification.

## Other decisions and their scope

| ADR | Recorded status and scope |
| --- | --- |
| [0001 — Word distribution](0001-distribution-model.md) | Proposed. Word distribution outside this extracted workspace. |
| [0004 — Shared AI workflow API](0004-shared-ai-workflow-api.md) | Proposed. Separate named workflow service. |
| [0005 — Local Package model](0005-local-package-model.md) | Accepted. Local document package identity, ordering and recovery. |
| [0006 — Word Assistant policy](0006-word-assistant-policy.md) | Provisionally approved for synthetic verification. |
| [0007 — Firm plugin host](0007-firm-plugin-host.md) | Accepted for offline proof. The package contract remains proposed. The External Plugins host is built and optional. |
| [0009 — Native UI foundation](0009-shared-native-ui-foundation.md) | Proposed record for the native Craft UI direction. Applies only to Firm Setup since 0028. 0014 governs PWA presentation. |
| [0010 — MCP session admission](0010-mcp-session-admission.md) | Proposed record. Session-admission contract is an approved draft. No verifier exists, so all sessions are refused. |
| [0011 — Unsupported platforms](0011-unsupported-platforms.md) | Accepted. NixOS, Nix packaging and BSDs are outside Linchpin's supported platform scope. |
| [0017 — Sign PWA drafts and recovery IDs](0017-sign-pwa-drafts-and-recovery-ids.md) | Proposed; the 2026-12-26 mail amendment is accepted. Sign drafts and mail stay in the firm stack, with non-authorizing recovery IDs in the browser; narrows 0014 and 0015 for Sign only. |
| [0018 — Staff workspace browser enhancements](0018-staff-workspace-browser-enhancement.md) | Accepted. Narrow presentation, local preview, same-tab navigation and pinned editor script exception to ADR 0014; no product or release-policy change. |
| [0019 — Per-module entitlements](0019-per-module-entitlements.md) | Accepted by the owner 2026-12-20. One `LM1` receipt per module including `chat`; LP2 stays valid; capability-negotiated rollout. Partly built: redaction, batch conversion and the MCP gateway are not built. |
| [0020 — Free local document conversion to Markdown](0020-local-document-conversion.md) | Proposed. Single-file PDF/DOCX to Markdown, local and free; batch is enterprise. The CLI is built. An amendment proposes a new OCR engine. |
| [0021 — Firm-hosted redaction](0021-firm-hosted-redaction.md) | Proposed. Redaction runs only on firm-controlled infrastructure; free tier 5 documents/month. |
| [0022 — Linchpin Capture, bot-free local meeting notes](0022-local-meeting-capture.md) | Record in Linchpin Web is implemented (2026-12-24 amendment). ADR 0028 excludes the desktop app. |
| [0023 — One Linchpin application and admin console](0023-single-admin-console.md) | Accepted. `/app` is the only Linchpin interface; native Admin retires; AI admin moves under Auth; Web-specific names retire. The 2026-12-26 amendment (one mail setting for each firm; amends 0012, 0015 and 0017) is accepted and built. |
| [0024 — Browser Sign completion lifecycle](0024-browser-sign-completion-lifecycle.md) | Accepted. Browser Sign is the Sign path: sequential signers, completion email, filing in the firm stack. Sending for a colleague (decision 4) is deferred. Built; hosted qualification is open. |
| [0025 — Sequential signing paid-tier gate](0025-sequential-signing-paid-tier-gate.md) | Accepted. Sequential multi-recipient signing is paid-tier only (an unexpired LP2 receipt from the licensing authority), gated at Send, fail-closed; the poller is unchanged. Amends 0024 decision 2. |
| [0026 — Draft, a Linchpin app plugin for court documents](0026-draft-app-plugin.md) | Accepted. Paid, opt-in court document editor in the browser; own `draft` module and service; client data stays in the firm stack. Amends 0007, 0014 decision 5, 0015 and 0019. Built; not qualified. A ninth amendment (firm templates, converted by a LawyerLabs service) accepted 2026-12-29. |
| [0027 — Keep unfinished staff work from any start page](0027-retained-staff-work.md) | Accepted. Same-tab switching keeps unfinished Share and Sign work from any signed-in page; amends 0018 decision 3 only. Built. |
| [0028 — The browser application is the only staff app](0028-browser-only-staff-app.md) | Accepted. Native Sign, Share and Admin are removed; Auth's desktop sign-in retires; Firm Setup and the CLIs stay. Amends 0009, 0012, 0014, 0022 and 0023. |
| [0029 — Licence sales](0029-licence-sales.md) | Accepted. A reduced copy of Keypost sells any offer; the licensing authority stays the only issuer, through one private sales API. Amends 0016 decisions 1 and 5. Not implemented. |
| [0030 — Finance, an app plugin with its own pages](0030-finance-app-plugin.md) | Proposed. The second app plugin. The staff application sends `/app/finance` to a separate loopback service. Own `finance` module. |
| [0031 — Time, an app plugin with an app-wide tool](0031-time-app-plugin.md) | Proposed. The third app plugin. Timesheet is a place in the rail, and Time is an app-wide tool that its service draws. Own `time` module. |
