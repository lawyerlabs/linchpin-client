# External Plugins: staff pages and results

Issue: lawyerlabs/linchpin-ops#71, part 2. Part 1 is in [external-plugins-admin.md](external-plugins-admin.md).

## What the pages do

The pages are in `services/app/src/router/plugin_pages.rs`. They are server-rendered and work without JavaScript.

- **`/app/plugins`** lists the plugins that the staff member can use.
- **`/app/plugins/{package}`** shows the text, choice, rows, button and status controls of the approved manifest. The destination is next to each action button.

Only a pressed action button sends values to a plugin. When a page opens, the app reads the list or the manifest from the plugin service. The backend gets no request.
"Add a row" makes the page again with one more row and also sends nothing to the plugin.

- **Read action:** runs when the staff member presses its button.
- **Write action:** first shows the exact values and the destination. The plugin service gives a single-use confirmation for exactly those request bytes. If a value changes, the confirmation does not work.
- **Changed plugin:** each form has the `revision` of the manifest and destination that the page showed. The app checks it, and the plugin service checks it again before it contacts the backend. If the plugin changed, the backend gets nothing.

## Results

- All plugin text is shown as plain text.
- The app checks each result again with the contract crate. It makes a link only for an HTTPS address on an approved `link_hosts` host.
- Each card shows its source, operation and time. A shortened list says that it is not complete.
- A read without a usable answer shows "No result". The staff member can try again.
- A write without a usable answer shows "Outcome unknown". The app does not repeat it.
- The result page replaces the plugin page. If the staff member leaves before the answer, the browser discards it.

## Configuration

Add `staff_credential_file` to the `plugins` section. It contains the service credential for the `linchpin:plugins:staff` audience.

```json
"plugins": {
  "origin": "http://127.0.0.1:8097",
  "credential_file": "/etc/linchpin/linchpin-app-plugins-credential.hex",
  "staff_credential_file": "/etc/linchpin/linchpin-app-plugins-staff-credential.hex"
}
```

Without this field, staff do not see Plugins and the pages answer "Page not found".

The optional `catalogue` block is in [2026-12-23-plugin-catalogue.md](2026-12-23-plugin-catalogue.md).

## Service changes

`GET /staff/v1/plugins` now returns `{"packages":[{"package":"…","label":"…"}]}`. Before, it returned only the IDs.

`GET /staff/v1/plugins/{package}` also returns `revision`, a hash of the installed manifest digest and the destination.
The action and `/confirm` routes require it in the `Linchpin-Plugin-Revision` header. If it is missing or does not match, the service answers 409 `plugin_changed`.

## Limits

- A missing receipt gives `module_not_activated`. Staff pages answer "Page not found". The app hides navigation after an admin or staff reply reports this state. After an app restart the state is unknown, so the entry shows until a reply updates it. Other pages make no extra service calls. An expired or invalid receipt keeps the entry and shows "Plugins are paused".
- The entries in Sign and Share (acceptance criterion 23) are in [2026-12-26-plugin-entries-sign-share.md](2026-12-26-plugin-entries-sign-share.md).

## Tests

`services/app/tests/it/plugin_pages.rs` runs the pages against the real plugin service in the same process, with a synthetic backend that records each request.

| Criterion | Test |
|---|---|
| 6: opening and typing send nothing | `opening_and_typing_send_nothing_to_the_backend`, `the_shell_script_never_submits_a_form` |
| 15: plain text and approved links only | `a_result_is_plain_text_with_only_approved_links_and_its_source`, `the_app_checks_links_and_source_again` |
| 17: keyboard only | Keyboard run below |

### Keyboard run

Date: 2026-12-23. Browser: Chromium through Playwright, at 1280 and 390 pixels. The run used only Tab, Enter, Space, arrow keys and typed text.
A temporary local server gave the real pages, the real plugin service and a synthetic backend. It is not in the repository. Auth was a test double.

1. As an administrator: upload a manifest, review it, approve it, enable it, save a key and give a staff member access.
2. As that staff member: open Plugins from the rail and open the plugin. Fill the text, choice and row fields. Result: the browser sent no request and the backend got no request.
3. Add a row with Space. Result: focus is on the first field of the new row.
4. Press the read button. Result: the backend got one request, and focus is on the result. Tab goes to the approved link.
5. Press the write button. Result: focus is on the confirmation heading, and the backend got no new request. Press "Change the values", press the write button again, and then confirm. Result: the backend got exactly one more request.
6. As the administrator: remove access, delete the key, disable the plugin and uninstall it.

Every control in the run had a name and a visible focus outline. The page had no horizontal overflow at 390 pixels.
If you press Enter in a text field, the browser presses the first button of the form. A write still asks for confirmation.
