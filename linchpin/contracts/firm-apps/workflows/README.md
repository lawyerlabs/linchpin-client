# Shared Linchpin workflows — #78 design scaffold

Status: proposed; not a loader, wire protocol, or supported API. [ADR 0007](../../../../docs/adr/linchpin/0007-firm-plugin-host.md) distinguishes portable workflows from post-build package installation. [Form v1](../form-v1.md) remains the ordinary form contract; do not tunnel Sign through its generic form submission.

## Shared host contract

A workflow declares a stable identity, its required host capabilities, and its approved service binding. The host owns launch, panel lifecycle, local document/window identity, focus, stale-reply handling, current policy checks and user consent. The workflow supplies typed inputs and receives typed results through its own adapter. Share these host responsibilities, not a generic service client or a common document payload.

| Workflow | Host capability | Scoped service |
|---|---|---|
| Sign | Immutable PDF snapshot and trusted preview | Signing draft, package and explicit-send operations |
| AI rewrite | Verified editable Body selection and local suggestion review | Existing AI workflow descriptor and `rewrite-selection` run |
| LinchpinShare | Immutable file snapshot (bytes and SHA-256) reviewed before encryption; encryption in the trusted bridge only | `ee/services/share`: ciphertext storage, claims and audit ([share-v1](share-v1.md), #138) |

A host that cannot prove a required capability reports the workflow unavailable. In particular, PDF and Print do not inherit permission to run Docs' Body rewrite just because they can open Sign. Opening a panel does not send content. Package approval, service authorization and per-action consent remain separate checks.

## Confirmed action policy (#79, #18)

Owner-confirmed requirements; not a claim that the current prototype implements allowance accounting or accepted-result recovery.

- **Decisions:** distinguish `allowed`, `denied` (known policy refusal), and `unavailable` (required capability or authorization/allowance cannot be verified). A host denial or unavailable decision dispatches no action request. The responsible service independently enforces authorization and allowance before the provider operation (for Sign, before distribution; draft preparation and inspection do not consume the allowance); UI and supported automation cannot bypass it. Keep policy enforcement outside the policy-free Sign lifecycle core. Host review, consent and firm approval remain separate checks.
- **Sign allowance:** ten accepted sends each UTC calendar month on the Free plan, per deployment in single-firm mode and per connected firm in hosted firm mode, regardless of caller ID. A Paid plan has no monthly limit. Assume one installation and one user with dedicated signing service/state. Installations sharing that state share the allowance. Retain existing authentication; this is not a new identity or access grant. Deny an eleventh counted send before distribution, with zero additional distribution calls. Preparation, draft save/reopen and existing status are separate from the send allowance.
- **Counted acceptance:** provider acceptance confirmed and durably recorded by the service counts once, even if the app loses the response. Reopening retrieves the recorded acceptance without redistributing. Acceptance is not email delivery.
- **Uncertain outcome:** genuinely uncertain provider outcomes remain uncounted and durably blocked against blind retry, including after restart or in another host. A lost app response alone does not invalidate recorded acceptance. If provider acceptance cannot be durably recorded, do not claim counted acceptance or permit a blind retry. This limits confirmed/counted sends, not all possible provider side effects. Later reconciliation accounting remains a separate decision; do not infer it from provider `DRAFT` status.
- **AI Assistant:** no access and zero AI-provider requests from UI or automation. The offline AI compatibility proof is not permission to enable the workflow. Ordinary editing remains available when an action is denied or unavailable.

`allowed` / `denied` / `unavailable` are pre-operation decisions, not replacements for post-dispatch `send_accepted` / `outcome_unknown`. No offline counters, billing, or central gate service. State files, wire changes and the bucket rule for a send spanning a UTC month boundary remain implementation-contract work; this note does not choose them.

**MVP boundary:** #104–#108 retain their existing closure requirements. Active service gates cannot be bypassed, but allowance qualification, the full plugin surface, #82, AI, and native Docs/Print integration are not additional MVP prerequisites.

## First workflow: Sign

| Contract surface | Docs | PDF | Print |
|---|---|---|---|
| Launch | Native command opens or focuses Sign | Native command opens or focuses Sign, separate from the certificate Signatures panel | Explicit Open in Sign hands off the generated print-output PDF for interactive review. Ordinary printing never invokes Sign. |
| Present | Host docks one panel per document window | Host docks the same workflow for the originating document/tab | Use an interactive Linchpin host; Print needs no docking API. Host selection/activation is not settled. |
| Snapshot source | Fixed export including unsaved edits | Fixed current PDF including edits, not a stale saved path | Final generated output including page selection/layout, not the original input |

A toolbar pin is another launcher, not an additional grant. Word's implementation seams are `crates/ui-egui/src/panes.rs` and `chrome/title_bar.rs` under the same UI crate; PDF's are `apps/pdf/crates/ui-egui/src/panels/side_panels.rs` and `hotbar.rs` under its UI crate. Share the workflow model, not either app's session or dock types. The host owns translated labels, theme, focus entry/return, accessible control roles, lifecycle and trusted confirmations.

## Contract sketch (not callable endpoints)

- **Open:** bind workflow instance to its origin and immutable snapshot handle. Resolve bytes only inside trusted host code; no file path or mutable document handle reaches a package. Opening or mounting is local; fetching an existing package is a distinct resume action.
- **Review and create:** host previews those bytes and obtains explicit review/creation consent. The scoped bridge submits only the reviewed bytes to `createDraft`; creation is never distribution. On an ambiguous create, no automatic retry.
- **Edit and resume:** `getPackage` and `savePackage` operate on a reference bound to this instance and approved destination, not an arbitrary provider or workspace. The service owns recipients, fields, order and message. Keep unsaved panel edits ephemeral; persist at most the opaque draft reference and minimal review/UI state in host-namespaced storage, never recipient data in the source document.
- **Send:** host shows the actual package summary and obtains explicit confirmation bound to the draft, PDF digest and package digest. Recheck current scope, policy and review before dispatch; the hosted signing service independently verifies provider state and both digests. A replacement PDF needs new review and placements checked against the replacement; never repurpose an existing draft for different bytes. A package edit invalidates send confirmation.
- **Close, switch or revoke:** a result belongs to its originating instance, never the currently focused window by default. Discard stale UI results; revocation prevents new calls but cannot retract a dispatched request. `send_accepted` does not mean delivered. `outcome_unknown` has no retry or clear action in any host. Reconciliation is an operator action outside Docs, PDF and Print.

## Second workflow: AI rewrite

The [AI adapter contract and mock proof](offline-ai-proof.md) reuse the same host lifecycle without going through Sign or the generic form transport. This is a #78 compatibility check, not approval to start #19 product rollout or to expand AI to PDFs.

## Upstream alignment and decisions still open

Use [craft-extensions at the reviewed revision](https://github.com/storytold/craft-extensions/tree/7c9c70be34e13d9c14508b7bc746feee00eecd9f) as the first comparison for package identity, version and per-app enablement. Its store is not a signing permission system. Before fixing a package format in #81, map those fields against the #80 fixture; retain separate admin approval for exact package bytes, actions, inputs and destination. Enabling a package must never grant access to a document or provider credential. Do not expose generic fetch, filesystem, command execution or grant editing.

Open decisions: how Print selects a receiving host and transfers a snapshot; how hosts share the renderer across their different UI dependency pins; what runtime isolation, if any, is needed beyond interpreting approved packages as data. Trusted in-process Rust is not a sandbox. No remote catalogue or third-party code loading is needed for the first proof.

Next: implement the [offline scenarios](offline-sign-proof.md) in a separate slice using one workflow model and a recording fake, **not** two signing editors. Use a bundled test workflow for this first proof; post-build installation is not required. Keep the #81 install-without-rebuild proof separate, using Intake. No live credentials, document uploads or service deployment are required.
