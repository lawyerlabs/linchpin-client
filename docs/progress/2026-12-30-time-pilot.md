# Time in the staff application

## Signed-in browser pilot

On 30 December 2026, we ran the staff application, Auth, plugin service, Draft, Time and Register locally with synthetic staff, matters and credentials. We provisioned Time before signing in. Record used synthetic microphone input. We navigated through Sign and Share. In a separate run with the local Sign module, a one-page PDF and its unsaved title survived opening and closing Time. We did not send a document or request a signature.

| Exercise | Observed result |
| --- | --- |
| Start Time in a Draft document and close the tool | The previous Case panel and its unsaved field returned. The full-page editor omits Record. |
| Continue on Sign, start Record and move to Share | The timer and recording ran together. Pausing Time left Record running. Saving the recording left Time paused. |
| Pause, resume, restart Time, stop and open Timesheet | The active timer survived restart. Stopping saved the work. An existing task could be started again from the recent list. |
| Switch tasks, interrupt the response and use a stale control in a second browser context | The stale pause was rejected. The two entries met at the same timestamp. |
| Submit invalid times and interrupt an entry submission | The correction stayed in the form. The lost response was reported as unconfirmed. Retrying saved the entry once. |
| Add and correct an entry with the keyboard | Day, Summary and CSV agreed on 25 minutes. Tab stops showed focus. Escape closed the tool. |
| Check a separate Timesheet with 200 entries | The total was 400 minutes. An inline correction persisted. |
| Try another person's direct entry URL as an administrator and as a second staff member | Reads and edits returned 403. The second company did not show the first company's entries. Closed and restricted matters were absent. |
| Revoke a company grant, then restore it | Direct access stopped and the history returned with the grant. |
| Disable and re-enable Time | Requests were refused immediately. The menu could take a minute to refresh. The paused timer and Timesheet survived. |

At 390, 820 and 1440 CSS pixels the tool worked in both light and dark themes. At phone width **More** opened Time. The running and paused bar sat above the menu, measured at least 44 CSS pixels high and left the end of the Timesheet reachable. Opening the tool hid the bar. These were emulated viewports and touch input. Physical-device and screen-reader checks remain separate.

The recent-task path reused the task and matter without retyping. The pilot did not establish a need for bulk editing or multi-level undo. Neither was evaluated as a substitute for correcting an individual entry.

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
