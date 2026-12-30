# Workspace controls and saving

The catalogue covers responsive rows, entity selectors, compact actions, resizable panels and the tool strip. Run scripts/test-layout.py against the catalogue in Blood. Review changed visual marks in light and dark at desktop and phone widths.

Only forms explicitly marked data-autosave use the shell draft protocol. The service must check the viewer, permissions, current revision and request key inside its save flow. A successful response supplies the edit path and revision on an output element and a fresh request key. The shell retries an uncertain request with the original values and key before sending newer edits. Unacknowledged changes stay in the current tab with a navigation guard. Closing the tab can lose those changes.

Draft keeps its document editor, revision checks and conflict recovery. Panel width preferences stay local. Recording retention can delete audio and remains explicit, as do policy changes, permissions, spending limits, recording consent and publication. Forms marked data-confirm require confirmation before submission.

## What saves automatically

| Work | Save behaviour and recovery |
| --- | --- |
| Draft documents | The editor saves changes and stops on conflicting revisions. Resolve conflicts in the editor. |
| Finance invoices, bills, credit notes and supplier credits | Valid new and existing drafts use the shell protocol above. Retry an uncertain save in the same tab. Issuing a document requires confirmation. |
| Panel widths | The browser remembers the preferred width for each task locally. Expanding a panel leaves that preference intact. |
| Rail, Finance tools and list filters | The tab remembers the desktop rail and Finance tool state. List filters are scoped to the viewer and list. A failed refresh clears stale results and counts while retaining the query for retry. |

## What requires a decision

| Work | Reason |
| --- | --- |
| Journal and opening entries | Creating a draft adds a book entry with no discard action in the journal. Save it explicitly. Posting is a separate confirmation. |
| Sign and Share | Save draft in Sign stores the request on the firm's server. Share keeps its review step before publication. Editing alone must never send either item. |
| Payments and bank lines | Confirm recording, applying or reversing payments, posting entries to accounts and posting transfers. Cancelling leaves the form editable. |
| Time, Record and connections | Starting or stopping work, consenting to recording and connecting an account require explicit actions. |

## UX8 verification

Run scripts/test-actions.py, scripts/test-control-states.py and scripts/test-layout.py with --blood pointing to Blood and --origin pointing to the local catalogue. The three suites passed 136, 36 and 24 checks respectively. The following observations include separate local trials with synthetic records.

| Stage | Evidence |
| --- | --- |
| A | With Create client open at 390, 900 and 1440 px, a long name and 100% or 200% text caused no horizontal overflow. Dates wrapped separately at 200% on the phone. |
| B | Entity selection covered 1, 7, 8 and 100 options, duplicate names, keyboard input, reset and revoked access. |
| C | Blood exercised sticky headings and identifiers during scrolling, keyboard menus and action layout down to 320 px in both themes. |
| D | A 230-invoice trial returned 58 matches. Opening a record and returning preserved filters. Switching staff cleared results, options and counts. |
| E | Repeated switches between Record and Research preserved unsent Sign instructions. A fresh page restored the resized Record width independently of Research. Grant changes removed unavailable tools. |
| F | Time selected a newly created matter and restored focus. A duplicate number kept the query. Invoice creation selected the new client. Both editors filled the 390 px viewport. |
| G | Two tabs reflected Time pause, resume and stop. Synthetic activity checks covered simultaneous tools, dismissal, disconnect and reconnect. No microphone was used. |
| H | After a simulated lost invoice response, the retry repeated the original request before saving later edits. A stale peer retained edits after HTTP 422. |

Visual approval is separate from these checks. Review the catalogue in both themes at desktop and phone widths before updating approved-look.txt.
