# The Email page shows and changes the mail server

Date: 2026-12-26. Ticket M6 of [one mail setting](../plans/one-mail-setting.md).

- `/app/admin/email` shows the server, the port, the security, the sender and the
  time of the last sign-in code that was sent and that failed. It does not show the
  user name or the password.
- A link opens the page of Auth that changes the server. If email is off, the link is
  "Set up email". If the server operator controls email, there is no link.
- Get started already lists Email with its status, so it has no new item.
- `rehearse_browser.py` changes to a second mail server with TLS. It uses only the
  keyboard on a small screen, checks the notices of the earlier server, and signs in
  with a code of the new server without a restart.
- `DESKTOP.md` and the instructions in the pilot download describe the browser first
  and setup second.
