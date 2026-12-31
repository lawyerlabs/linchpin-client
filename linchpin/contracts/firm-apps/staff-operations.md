# Staff-browser audience and operations contract

Defined for the #273 PWA batch. Supplements
`workflows/share-admin-proposed.md` and
`sign/staff-authorization-requirements.md`, which cover the
management and placement flows. This document covers the two
staff-sender audiences introduced in #283 and #284.

## Separation from management audiences

`linchpin:sign:management` and `linchpin:share:management` cover
administrator operations (plan management, enrolment, device
management). A token for those audiences fails `wrong_audience` on
every staff route, and vice versa. This is a second containment layer
during the #285 policy rewrite; the policy check is the primary gate.

## Audiences

### `linchpin:sign:staff`

| Operation | Kind | Target type | `auth_user_id` required? | Missing owner returns | Phases |
|---|---|---|---|---|---|
| `sign.submission.send` | mutation | `sign_submission` | yes (every phase) | `invalid_target` | Admission, Effect, Disclosure |
| `sign.submission.read` | read | `sign_submission` | yes (every phase) | `invalid_target` | Admission, Disclosure |
| `sign.draft.create` | mutation | `sign_draft` | no at Admission; yes at Effect/Disclosure | `invalid_target` | Admission, Effect, Disclosure |
| `sign.draft.save` | mutation | `sign_draft` | yes (every phase) | `invalid_target` | Admission, Effect, Disclosure |
| `sign.draft.read` | read | `sign_draft` | yes (every phase) | `invalid_target` | Admission, Disclosure |
| `sign.draft.list` | read | `sign_installation` | yes (every phase) | `invalid_target` | Admission, Disclosure |
| `sign.draft.delete` | mutation | `sign_draft` | yes (every phase) | `invalid_target` | Admission, Effect, Disclosure |
| `sign.record.list` | read | `sign_installation` | yes (every phase) | `invalid_target` | Admission, Disclosure |
| `sign.record.read` | read | `sign_record` | yes (every phase) | `invalid_target` | Admission, Disclosure |
| `sign.record.delete` | mutation | `sign_record` | yes (every phase) | `invalid_target` | Admission, Effect, Disclosure |

**Target ID**: the Sign request or draft ID (product-assigned, opaque to Auth).

**Target owner**: every phase of both operations names the owner in
`target.auth_user_id`. A missing or malformed owner is denied
`invalid_target`. The owner must be an active firm member. A caller who
is not the owner needs a live member link (policy v4, ADR 0024).

`sign.submission.send` covers both the initial POST and idempotent
replay of an existing submission. `sign.submission.read` covers
GET `/v1/submissions/{id}` (status and recovery).

The five `sign.draft.*` operations were added in #278. For
`sign.draft.save`, `sign.draft.read`, `sign.draft.list`, and
`sign.draft.delete`, the owner (`auth_user_id`) is required in every
phase including Admission. Auth validates that the owner is an active
firm member and denies `invalid_target` when the owner is absent.
`sign.draft.list` names the installation as its target; the owner
identifies whose drafts are listed. `sign.draft.create` does not need an
owner at Admission (the draft does not exist yet); the product assigns
the owner, and Auth requires it at Effect and Disclosure.

**Member-link rule (policy v3, #278):** an administrator may grant a
*caller* permission to act for a named *owner* on this audience. When
a request names an owner in `auth_user_id` and the caller (token
subject) is not the owner, Auth checks for a live member link before
denying:

- Both caller and owner must be active firm members.
- A link is one-way: a link from C to O does not imply O can act for C.
- Links are not transitive: C→O and O→D does not let C act for D.
- Administrators have no implicit link; they receive the same check.

The link check runs in every phase where the owner is validated (all
phases for `sign.draft.save`, `sign.draft.read`, `sign.draft.list`, and
`sign.draft.delete`; Effect and Disclosure for `sign.draft.create`).

The allow decision for a linked request carries `owner_user_id` (the
owner's Auth user ID) in addition to `user_id` (the caller). Both
parties are recorded in the `member_link_used` audit event along with
the link row ID and the granting administrator's user ID.

### `linchpin:draft:staff`

| Operation | Kind | Target type | `auth_user_id` required? | Missing owner returns | Phases |
|---|---|---|---|---|---|
| `draft.document.create` | mutation | `draft_document` | no at Admission; yes at Effect/Disclosure | `invalid_target` | Admission, Effect, Disclosure |
| `draft.document.save` | mutation | `draft_document` | yes (every phase) | `invalid_target` | Admission, Effect, Disclosure |
| `draft.document.read` | read | `draft_document` | yes (every phase) | `invalid_target` | Admission, Disclosure |
| `draft.document.list` | read | `draft_installation` | yes (every phase) | `invalid_target` | Admission, Disclosure |
| `draft.document.export` | read | `draft_document` | yes (every phase) | `invalid_target` | Admission, Disclosure |
| `draft.document.delete` | mutation | `draft_document` | yes (every phase) | `invalid_target` | Admission, Effect, Disclosure |
| `draft.document.recover` | mutation | `draft_document` | yes (every phase) | `invalid_target` | Admission, Effect, Disclosure |
| `draft.proceeding.create` | mutation | `draft_proceeding` | no at Admission; yes at Effect/Disclosure | `invalid_target` | Admission, Effect, Disclosure |
| `draft.proceeding.save` | mutation | `draft_proceeding` | yes (every phase) | `invalid_target` | Admission, Effect, Disclosure |
| `draft.proceeding.read` | read | `draft_proceeding` | yes (every phase) | `invalid_target` | Admission, Disclosure |
| `draft.proceeding.list` | read | `draft_installation` | yes (every phase) | `invalid_target` | Admission, Disclosure |
| `draft.proceeding.delete` | mutation | `draft_proceeding` | yes (every phase) | `invalid_target` | Admission, Effect, Disclosure |

Owner, phase and link rules are exactly those of `sign.draft.*`: `create`
operations do not need an owner at Admission and require it at Effect and
Disclosure; every other operation requires the owner in every phase. The list
operations name the installation as their target; the owner identifies whose
documents or proceedings are listed.

**Draft-link rule (policy v5):** a Draft link is stored apart from Sign
member links (`draft_links`, schema v11) and satisfies only
`linchpin:draft:staff` operations. A Sign link never satisfies a draft
operation and a Draft link never satisfies a sign operation. The same
one-way, non-transitive, revocable, both-members-active, no-implicit-
administrator rules apply. Use of a Draft link writes a `draft_link_used`
audit event (same shape as `member_link_used`) identifying the Draft product.
Draft links are granted, revoked and listed only through the service-proof
JSON route (`POST /internal/v1/members/links*` with `product: "draft"`); the
Auth browser form route manages Sign links only. A Draft grant on the JSON
route requires `"acknowledged": "all_client_files"`; the caller must have
shown the warning first. The linchpin-app People page shows, before the
administrator confirms, that a Draft link opens ALL of the owner's client
files and that access is not by matter. Link grant, revoke and list accept an explicit `product`
value (`sign` or `draft`); a request without the value keeps the Sign meaning.

**Linked owners for lists:** `POST /internal/v1/draft/linked-owners` (service
credential bound to `linchpin:draft:staff`, plus the delegated staff token)
returns the user id and display name of each ACTIVE owner with a live Draft
link to the caller — never Sign links, the caller, or emails. It grants no
access: each list still passes its own admission check with the owner. The
reply is capped (`MAX_LINKED_OWNERS`); over the cap the call is refused, never
truncated. An Auth without this route yields `Unavailable`, never an empty
list. A caller may hold at most 32 live Draft links: granting a new link beyond
that is refused with HTTP 409 / `draft_link_limit_reached` (regranting a live
link is unaffected). Links to inactive owners still count until revoked.
Disabling a member does not revoke Draft or Sign links: they give no access
while the member is disabled, and work again if the member is enabled.

### `linchpin:finance:staff`

| Operation | Kind | Target type | Who | Phases |
|---|---|---|---|---|
| `finance.use` | read | `finance_installation` | Each active person of the firm | Admission, Disclosure |
| `finance.administer` | read | `finance_installation` | Active administrators only; others receive `not_permitted` | Admission, Disclosure |

The target is always the product installation itself. The Finance service asks
`finance.administer` to know whether the person is an administrator, and
`finance.use` when Auth refuses that. Auth does not decide who can open
Finance: the plugin service has the approval, the access list and the licence,
and Finance has the level of each person for each company.

**Names of the staff:** `POST /internal/v1/finance/people` (service credential
bound to `linchpin:finance:staff`) with `{"product_installation_id": "lps_..."}`
returns `{"people": [{"user_id", "display_name", "active"}]}`. It includes
people who left, because the change history of the books shows names. It never
includes an email address, and grants no access.

### `linchpin:time:staff`

| Operation | Kind | Target type | Who | Phases |
|---|---|---|---|---|
| `time.use` | read | `time_installation` | Each active person of the firm | Admission, Disclosure |
| `time.administer` | read | `time_installation` | Active administrators only; others receive `not_permitted` | Admission, Disclosure |

The rules are the same as for `linchpin:finance:staff`. `time.administer`
permits a person to give and remove Time access for each company. It gives no
access to the time of another person.

**Names of the staff:** `POST /internal/v1/time/people` (service credential
bound to `linchpin:time:staff`). The request and the answer are the same as for
Finance. The credential of one app is refused on the address of the other.

### `linchpin:share:staff`

| Operation | Kind | Target type | Phases |
|---|---|---|---|
| `share.own.publish` | mutation | `share` | Admission, Effect, Disclosure |
| `share.own.list` | read | `share_installation` | Admission, Disclosure |
| `share.own.delete` | mutation | `share` | Admission, Effect, Disclosure |

**`share.own.list` target is `share_installation`**, not `share_sender`,
because Share learns the authenticated user's sender ID only from the
allow decision. Auth validates target shape; Share enforces that the
listed shares belong to that sender.

**Product-side ownership check is mandatory.** Auth validates that the
token is live and the principal is an active firm member (policy v2).
Share must additionally verify that the share targeted by
`share.own.publish` and `share.own.delete` belongs to the sender
mapped from the authenticated user before executing the operation.

**First publish links the sender.** An admitted `share.own.publish` for a
user with no linked sender creates one, named by the Auth user ID, inside
the gated write. Reads and other writes never create one. A disabled
sender stays refused and is never replaced.

### `linchpin:plugins:management` and `linchpin:plugins:staff`

| Audience | Operation | Kind | Target type |
|---|---|---|---|
| `linchpin:plugins:management` | `plugins.inspect` | read | `plan_installation` |
| `linchpin:plugins:management` | `plugins.manage` | mutation | `plan_installation` |
| `linchpin:plugins:staff` | `plugins.list` | read | `plan_installation` |
| `linchpin:plugins:staff` | `plugins.run` | mutation | `plan_installation` |

### `linchpin:ai:management`

Administrator-only audience (ADR 0023 T3). Non-administrators are denied
`not_permitted` by the admission check and refused `AdminRequired` at
session delegation; unknown operations are denied `unknown_operation`.

| Operation | Kind | Target type | Phases |
|---|---|---|---|
| `ai.activity.read` | read | `ai_installation` | Admission, Disclosure |
| `ai.provider.read` | read | `ai_installation` | Admission, Disclosure |
| `ai.provider.connect` | mutation | `ai_installation` | Admission, Effect, Disclosure |
| `ai.provider.disconnect` | mutation | `ai_installation` | Admission, Effect, Disclosure |
| `ai.model.read` | read | `ai_installation` | Admission, Disclosure |
| `ai.model.update` | mutation | `ai_installation` | Admission, Effect, Disclosure |
| `ai.model.test` | mutation | `ai_installation` | Admission, Effect, Disclosure |

## Policy

Policy version 2 (implemented in #285) admits any active firm member
for staff audiences. Management audiences still require an active
administrator. Non-administrators on a management audience receive
`not_permitted`. Previously (policy v1) all audiences required an
administrator; that restriction is lifted for staff audiences by #285.

Policy version 3 (#278) adds the member-link rule for `sign.draft.*`
and other owned Sign operations. Callers accept versions 1 to 5.

Policy version 5 adds the `linchpin:draft:staff` audience and the separate
Draft-link rule. Callers accept versions 1 to 5. Upgrade every consumer
before Auth, or together: an older consumer refuses policy version 5. An
older Auth binary refuses a v11 database, so a rollback needs a restored
backup.

Policy version 4 (ADR 0024) applies the member-link rule to
`sign.submission.send`, `sign.submission.read` and the `sign.record.*`
operations. Auth does not store submission ownership: the product journal
does. The app refuses a submission whose owner is not the caller: sending for a
colleague is not part of 0.1.1.

## Wire errors exposed to callers

| Auth response | HTTP status | Body `error` | Client interpretation |
|---|---|---|---|
| `DraftLinkLimitReached` (32 live Draft links per caller) | 409 | `draft_link_limit_reached` | `Error::Conflict("draft_link_limit_reached")` |
| `RateLimited` (delegation cap) | 429 | `rate_limited` | `Error::Unavailable` |
| `Unavailable` | 503 | `unavailable` | `Error::Unavailable` |

The 429/`rate_limited` response was added in #291 (previously 503).
Browser sessions have a separate ceiling of 32 live delegated tokens per
registered audience. Shell, management and Share activity do not consume the
Sign status-recovery budget.
At the ceiling, Auth refuses a product audience with `RateLimited`. For the
page check audience `linchpin:app:session` and the Share staff audience
`linchpin:share:staff`, Auth ends the oldest token of that session and issues
the new one, because the app needs one token for each page and each Share
request. The check of each token does not change.
Callers that treat `Unavailable` as a transient error are unaffected.
