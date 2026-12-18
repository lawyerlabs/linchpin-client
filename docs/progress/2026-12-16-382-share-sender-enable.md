# #382 Share: re-enable a sender

- Added `share.sender.enable`: store operation, v1 and v2 management routes, `share-server admin sender enable SENDER_ID`, and the Auth admission registry entry (administrators only).
- Enabling a disabled sender revokes devices enrolled before the disable and retires pending enrolment codes. The member enrols a device again. Enabling an enabled sender changes nothing.
- Adding a sender for a member whose sender is disabled returns 409 `already_linked` with that sender's ID and `"disabled": true`. No second sender is created.
- Events `sender_disabled` and `sender_enabled` are recorded.
