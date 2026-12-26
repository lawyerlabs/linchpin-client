# Change the firm mail server in the browser

Date: 2026-12-26. Ticket M5 of [one mail setting](../plans/one-mail-setting.md).

- Auth serves `/mail` on the staff listener only. An administrator enters the new
  server, uses a passkey, and enters the code that the new server delivers. Then
  Auth tells each active administrator through the earlier server and replaces the
  setting. Sign and Auth use it for the next message.
- The settings and the password stay in the memory of Auth until the code is right:
  5 minutes for the passkey, 10 minutes for the code. A restart drops them. There
  is no database migration.
- The passkey check is kept with the settings that it approves. Another session,
  other settings or a second use do not work.
- The passkey must not be newer than the session. A stolen session can add a passkey,
  but cannot use it here. A new sign-in is necessary, and Auth sends its notice.
- If the passkey that approved the change is removed before the last step, the change
  stops.
- The audit record gets `mail_test`, `mail_change_notice` and `mail_change`. If the
  start of the change cannot be recorded, the setting stays.
- One administrator can start 10 changes in an hour. Five wrong codes end a change.
- Auth refuses loopback and link-local addresses, and connects to the address that
  it checked. Private addresses are possible, because a firm can have its own relay.
- Only the `auth` service can write to the mail folder in Compose and systemd.

Not in this change: the button on the Email page of the application (M6).
