# Time in the staff application

## Signed-in browser pilot

On 30 December 2026, we ran the staff application, Auth, plugin service, Draft, Time and Register locally with synthetic staff, matters and credentials. We provisioned Time before signing in. Record used synthetic microphone input. We navigated through Sign and Share. In a separate run with the local Sign module, a one-page PDF and its unsaved title survived opening and closing Time. The disconnected hosted Sign destination returned HTTP 503 twice. We did not send a document or request a signature. An earlier Draft executable could not open the editor with the updated plugin service. Repeating the pilot with matching service versions resolved that failure.

| Exercise | Observed result |
| --- | --- |
| Start Time in a Draft document and close the tool | The previous Case panel and its unsaved field returned. The full-page editor omits Record. |
| Continue on Sign, start Record and move to Share | The timer and recording ran together. Pausing Time left Record running. Saving the recording left Time paused. |
| Pause, resume, restart Time, stop and open Timesheet | The active timer survived restart. Stopping saved the work. An existing task could be started again from the recent list. |
| Interrupt switch and stop responses, retry and use a stale control in a second signed-in session | The switch replay and stale pause were rejected. Retrying stop created no duplicate. The two entries met at the same timestamp. |
| Submit invalid times and interrupt an entry submission | The correction stayed in the form. The lost response was reported as unconfirmed. Retrying saved the entry once. |
| Add and correct an entry with the keyboard | Day, Summary and CSV agreed on 25 minutes. Tab stops showed focus. Escape closed the tool. |
| Check a separate Timesheet with 200 entries | The total was 400 minutes. An inline correction persisted. |
| Try another person's direct entry URL as an administrator and as a second staff member | Reads and edits returned 403. The second company did not show the first company's entries. Closed and restricted matters were absent. |
| Revoke a company grant, then restore it | Direct access stopped and the history returned with the grant. |
| Disable and re-enable Time | Requests were refused immediately. The menu could take a minute to refresh. The paused timer and Timesheet survived. |

At 390, 820 and 1440 CSS pixels the tool worked in both light and dark themes. At phone width **More** opened Time. The running and paused bar sat above the menu, measured at least 44 CSS pixels high and left the end of the Timesheet reachable. Opening the tool hid the bar. These were emulated viewports and touch input. Chromium exposed named actions in its accessibility tree. Validation focused the alert and kept the typed task. Physical-device and screen-reader checks remain separate.

The recent-task path reused the task and matter without retyping. The pilot did not establish a need for bulk editing or multi-level undo. Neither was evaluated as a substitute for correcting an individual entry.

The staff shell test rendered Time and Assistant together and checked that another session could not inherit Assistant. A separate Assistant browser exercise used the protected service with synthetic inference at 390, 900 and 1550 pixels. It verified right-panel chat, saved copies and Draft context. The browser driver waited for the frame to navigate before reusing its controls.

## Separate firms and day boundaries

Two firms ran concurrently with distinct origins, Auth and Time installation IDs, deployment IDs, sessions and data directories. A staff member at each firm saved a different entry. In both directions, a signed-in request for the other company’s Day, CSV or entry edit returned 403. A session from the other firm returned 401 for all three operations. After all 12 refusals, each firm still had exactly its own entry in Day and CSV.

A separate service test in the Toronto time zone split a 13-hour timer across two calendar days and reconciled the total. The clock-change and midnight entry tests passed as well.

## Signed package and recovery pilot

We used a disposable local Docker stack and test signing keys. These installation checks ran separately from the signed-in browser exercise.

| Operation | Observed result |
| --- | --- |
| Install Assistant alone | No Register or model package was required. With the optional relay off, Assistant reached no other app. |
| Install Finance, then add Time | Register upgraded from revision 1 to 2. Finance retained its data. |
| Install Time, then add Finance | Time installed Register 2. Finance reused it. |
| Run all three apps | Each app had a separate gate. Finance and Time reached Auth, the plugin service and Register. Register reached only Finance and Time. There was no default route. |
| Remove Finance or Time | The other app, Register and Assistant kept their containers. Removing the last dependent app removed Register. Reinstallation preserved the data. |
| Attempt to remove or downgrade a required Register | The installer refused both operations. |
| Tamper with a package, then try a signed update that fails to start | The tampered package was refused. The failed update rolled back. All five Time tables matched, including 205 entries and three timers. |
| Repeat setup and restore an encrypted stack backup into an empty data folder | All 21 credential files matched. The restored release started and passed its health check. |
| Check and restore a Time snapshot after changing the test database | The original five tables matched again. The displaced copy was retained and the release passed its health check. |

A separate Docker network exercise moved synthetic services from the old subnet to the expanded subnet and verified distinct addresses and retained records. It did not exercise a production rolling upgrade. Follow the [upgrade procedure](../../deploy/compose/RELEASE.md#upgrade-an-earlier-app-network) before installing Time on an existing stack.

## Licence and package verification

In a separate loopback exercise the Rust client verified signed licence receipts and downloaded signed Docker archives from a local licensing service backed by PostgreSQL. Each licence admitted its own download. All six requests for another licence's app were refused. Receipts expired at the deadline and failed when presented for another installation.

| Licence | Verified download |
| --- | --- |
| Finance | Finance and Register 2 |
| Time | Time and Register 2 |
| Chat | Standalone Assistant |

## Before release

- Use a matched signed release and the approved package keys. Verify the configured archive service over HTTPS and confirm the expected package identities and revisions. Never distribute the test signer or a synthetic release.
- Check the current stack and back up each app before changing the network. Schedule downtime for shared Register upgrades. If the release rolls back, keep the original settings and investigate before continuing.
- Confirm company access and the absence of unintended grants. Test the previous apps again and check a fresh Time snapshot after installation.

The pilot did not use a production key, a customer deployment, live billing or a hosted download endpoint. It does not authorize promotion.
