# Draft: court documents end to end

The proof for lawyerlabs/linchpin-ops#87 (G1). One command runs each automated check:

```sh
PYTHON=/path/to/python scripts/test-draft.sh EDITOR_DIR CHROMIUM EVIDENCE_DIR
```

It runs the tests of the contract, the documents, the Draft service and the app. Then it
runs all parts of `scripts/test-draft-browser.py` with the real editor, Draft service and
Apply program. All data is synthetic. CI runs the Rust tests. It does not run the browser
parts, because CI has no editor bundle.

## New browser parts

- `people`: two staff members. Create, fill, edit, close, open in a second browser, conflict,
  save the text as a new document, restore, delete and recover.
- `documents`: all six document types from one proceeding. A later change to the proceeding
  does not change them.
- `faults`: the network stops, Auth stops, the licence ends and the access ends.
- `keyboard`: each task outside the document, without a mouse.

After each part, the script examines browser storage, caches, cookies and addresses. It also
fails on a request to another place.

## Defects that this work found and corrected

- **Keyboard trap:** Tab and Escape stay in the document, so the keyboard could not leave it.
  F6 now goes from the document to the panels. Shift+F6 goes to the Save and Apply buttons.
  A line above the document says this.
- **Share after the licence ends:** the page hid the buttons, but the Draft service accepted
  a direct request for a hand-off. It now refuses it. Word and PDF downloads still work.
- **Research after the licence ends:** an open tab could still search. The app now asks the
  Draft service for access and the licence before each Research call.

## Tests for each criterion

`browser: edit` is the part `edit` of the browser script.

| Criterion | Tests |
|---|---|
| 1 | `each_page_needs_the_host_a_session_the_origin_and_draft_access`, `a_draft_link_opens_the_documents_of_that_owner_only`, `other_members_and_sign_links_get_the_reply_of_an_unknown_id`, `no_session_no_draft_access_or_no_plugin_answer_refuses_every_route`, `browser: people` |
| 2 | `no_address_header_or_log_line_has_an_id_or_client_text`, `marker_text_is_in_no_log_error_url_or_audit_event`, the storage check after each browser part |
| 3 | The request check in each browser part |
| 4 | `typed_characters_and_long_lists_stay_exact`, `values_become_the_text_of_the_document`, `browser: documents` |
| 5 | `an_empty_draft_names_what_is_missing_and_shows_no_sample_text`, `an_empty_draft_builds_with_empty_fields`, `browser: documents` |
| 6 | `another_device_gets_the_same_bytes_and_a_second_tab_gets_a_conflict`, `browser: people` |
| 7 | The same service test, `text_that_lost_a_conflict_becomes_a_new_draft_of_the_same_owner`, `browser: conflict`, `browser: people` |
| 8 | `browser: session`, `browser: faults` |
| 9 | `editor_save_preserves_values_and_altered_lock_is_refused_only_on_apply`, `restore_brings_back_values_and_text_as_a_new_manual_revision`, `browser: edit`, `browser: restore` |
| 14 | `browser: keyboard` |
| 15 | `editor_files_are_checked_code_and_the_word_file_does_not_need_them`, `browser: without-editor` |
| 17 | `the_menu_shows_draft_only_to_people_who_can_use_it`, `access_false_after_disable_uninstall_and_grant_removal`, `browser: faults`. No function deletes the drafts when Draft is disabled or uninstalled. |
| 24 | `an_inactive_licence_stops_changes_but_not_the_way_out`, `an_expired_licence_leaves_read_download_delete_and_recover`, `research_sends_only_the_typed_words_and_offers_citations_with_approved_links`, `browser: faults` |
| 26 | `one_proceeding_fills_every_document_and_a_later_change_stays_out`, `browser: documents` |
| 28 | `changed_values_reach_every_field_and_staff_text_stays`, `a_changed_or_missing_part_is_refused`, `a_missing_field_in_fixed_wording_is_refused`, `applying_the_result_again_changes_nothing`, `browser: edit` |

## Security review

Read in full: the Draft pages and API of the app, the editor page and its script, Research,
and the Draft service with its store, audit log, Apply program and Word file checks.
There is no open critical, high or medium finding.

| Finding | Level | Result |
|---|---|---|
| Share hand-off without an active licence | Low | Corrected, with a test |
| Research without an active licence | Low | Corrected, with a test |
| The app keeps the numbers of used create forms for 24 hours, at most 65,536. After 65,536 creates in 24 hours, no person can create an item until old numbers expire or the app restarts. No data is lost or shown. | Low | Recorded |
| A person who can write to the disk of the service can put back an old valid record. The service does not detect this. | Low | Recorded in `store.rs` |

The same model wrote and reviewed much of this code, so this is not an independent review.

## Not tested here

- Auth, plugin access and Share are fakes in the browser parts. The Rust tests of each
  service cover the real checks. No test used the staff accounts of a running stack.
- No test in Microsoft Edge on Windows.
- The operator must complete one synthetic proceeding with a statement of claim and an
  affidavit, and accept the result.
