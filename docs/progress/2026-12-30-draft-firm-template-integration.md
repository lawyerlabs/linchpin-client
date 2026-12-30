# Draft firm templates through the staff workflow

The client stages build on the publisher permission and firm template routes from PR #410.
In **Admin → External Plugins → Draft → Staff access**, an administrator can grant or revoke
**Publishes templates** separately from ordinary Draft access. Revoking Draft access also removes
publishing access. A staff member with ordinary Draft access can use a published template.

The Draft pages cover upload screening, conversational correction, package review, publishing
a version, withdrawal and deletion, and grouped fields for Apply and export. A conflicting
correction or publish request preserves the user's input and gives them the current state.
Existing documents can still be filled from a withdrawn or deleted version.

## Qualification

The synthetic tests exercise screening before a hosted call, signature and digest refusal,
administrator and publisher permissions, formatting and repeated field values, and applying
after deletion. A synthetic hosted connection also checks that creating, applying and exporting
a document with filled values makes no hosted call.

The earlier synthetic browser runs used the fallback field editor. This integration does not
qualify the embedded editor, opening the export in Microsoft Word, or a guided template backup
and restore. The hosted converter and the open letterhead, package binding and key decisions
are tracked in the [firm templates spec](../specs/draft-firm-templates.md).

On first open, the Draft service upgrades the state key format while preserving the key and
existing ciphertext. An older service needs a separate pre-upgrade backup. See
[Draft backup and restore](../../deploy/firm/backup/README.md).
