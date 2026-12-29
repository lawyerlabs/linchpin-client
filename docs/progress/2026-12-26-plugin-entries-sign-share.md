# Plugin entries in Sign and Share

Issue: lawyerlabs/linchpin-ops#76. This covers acceptance criterion 23 of the External Plugins spec, section 8.

## What changed

- The Tools panel in Sign has a **Plugins** tab. Share has a Tools panel with the same tab.
- The tab has one link. It opens `/app/plugins?app=sign` or `/app/plugins?app=share` in a new tab. Unfinished work stays in the first tab.
- That page lists only the plugins that the staff member can use and that declare the app in the approved manifest. Each one opens the existing page, `/app/plugins/{package}`.
- `GET /staff/v1/plugins` now also returns `apps`, the apps that the approved manifest declares.
- `/app/plugins` still lists every plugin that the staff member can use.

## Why the list is not in the panel

Sign and Share make no call to the plugin service. A plugin service that is slow, stopped or paused cannot delay or break them. The new tab shows the specific problem.

Thus the Plugins tab can show when no plugin declares the app. The list then says so.

## What the plugin page learns

- The link is fixed. It names only the app: no document name, content, ID or recipient.
- The link has `noopener noreferrer`. The plugin page gets no Referer and no access to the first tab.
- The app does not pass on the `app` value or a Referer to the plugin service.

## Limits

- The entry shows if staff plugin pages are configured. It goes away after the plugin service reports that the module was never activated. This is the same rule as for Plugins in the menu. An open page changes after a reload.
- An app with an older plugin service gets no `apps`. The Sign and Share lists are then empty.

## Tests

`services/app/tests/it/plugin_pages.rs` uses the real plugin service in the same process.

| Case | Test |
|---|---|
| Declared and not declared | `an_app_lists_only_the_plugins_that_declare_it` |
| No access | `staff_without_access_do_not_see_the_plugin_in_an_app` |
| Module not active | `an_inactive_module_does_not_change_sign_or_share`, `a_module_that_is_not_activated_removes_the_entry` |
| Service unavailable or slow | `sign_and_share_do_not_wait_for_the_plugin_service` |
| No document data | `an_entry_sends_nothing_about_the_open_document` |

`plugins_learn_nothing` in `scripts/test-workspace-browser.py` checks the Referer, the opener and the kept work in Chromium. `a_published_share_keeps_its_tools` checks that the Tools button stays on a narrow screen. They use the real `shell.js` and stand-in pages. CI does not run this script.
