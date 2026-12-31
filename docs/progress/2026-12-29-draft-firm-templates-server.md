# Firm templates: permission and Draft service

First part of the firm server slice of the
[firm templates spec](../specs/draft-firm-templates.md).

- Built: the **Publishes templates** grant in the plugin service, the four `draft.template.*`
  operations in Auth, and import, review, publish, document creation and Apply in the Draft
  service.
- The Draft config has an optional `template_keys` list. Without a key, every import is refused.
  The key of the test fixtures is always refused.
- Templates are in `templates/` in the Draft state directory, encrypted. The guided backup copies
  that directory, but no restore test covers it yet.
- Not built: any page, so no person can use this yet. Not built: withdraw, delete, the upload
  check and the connection to the hosted service.
- Not proven: no filled file was opened in Microsoft Word or in the Draft editor.
