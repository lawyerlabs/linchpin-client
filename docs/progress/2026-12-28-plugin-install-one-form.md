# External Plugins: install in one form

- Before, an administrator added a version, opened its review, approved it, enabled it, opened the plugin page, saved each key and gave access to each person. Each step was a separate page.
- Now "Review and install" in the catalogue, or an upload, opens the review. The review has the keys and the staff list. "Approve and install" does the rest and opens the plugin page.
- An update asks only for keys that are not saved and shows only staff without access.
- After each later change, the plugin page opens again with the result.

## Look

- The plugin pages use the parts of the component catalog: lists, status labels, facts, and one line for buttons that belong together. No shared part changed its look.
- A page has one main button. A form that is not the next step stays closed: a new key for a saved key, and the renewal of an active licence.
- "Disable" is a soft button, because it has no confirmation page and "Enable this version" reverses it.
- The catalog has a new screen, "Manage a plugin", with synthetic data.

## What did not change

- The plugin service and its routes. The app still sends a separate request for the approval, the enable, each key and each person, so the audit list has the same events.
- The approval has the same content and uses a single-use confirmation for the exact version and destination. No staff member is chosen by default.
- The health check at the enable. Keys and access are sent only after it passes.

## When a step fails

The app stops at the first refusal and sends nothing more. It does not undo the steps before it. The page names the step that did not finish.

## Tokens

Auth refuses the 33rd live administrator token of a session. An admin page now takes one token for all of its requests, so an install for many staff works. Auth and the plugin service still check the token for each request.

## Limits

- "Enable this version" stays on the plugin page, for a disabled plugin.
- The licence activation is still a separate step before the first install.
