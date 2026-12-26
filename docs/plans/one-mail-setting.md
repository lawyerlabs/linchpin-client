# Plan: one mail setting for each firm

**Note (2026-12-26):** Complete. Merged in PRs #321 to #327.

Delivers the [2026-12-26 amendment of ADR 0023](../adr/linchpin/0023-single-admin-console.md#amendment-one-mail-setting-for-each-firm-2026-12-26).
Each ticket is one PR from `origin/dev` to `dev`. Do not start before the owner
accepts the amendment and the first staff pilot is released.

Step 1 gives both services one setting. Step 2 lets an administrator change it in
the browser. Step 1 is useful without step 2.

## The setting

| | Guided stack | Linux script |
|---|---|---|
| Folder | `data/mail-config` | `/var/lib/linchpin/mail` |
| Path in the services | `/instance/mail` | `/var/lib/linchpin/mail` |
| Setting | `mail.json` | `mail.json` |
| Password | `smtp-password-<random>` | `smtp-password-<random>` |

- `mail.json` holds the present `email_delivery` value. There is no new format.
- The service user owns the folder (mode 0700) and the files (mode 0600).
- To change the setting: write a password file with a new name, replace `mail.json`
  in one operation, then delete the earlier password file. After an interruption,
  `mail.json` always names a complete password file.
- Each service has one new top-level field, `mail_file`: the absolute path of
  `mail.json`. In Auth it replaces `email_delivery`. In the application it replaces
  `sign.mail`.

## Step 1: one setting

### M1: Both services can read the shared setting

- **Scope:** `crates/sendmail`: read `mail.json` with `read_private`, and return a
  delivery or "off". Move the `"disabled"` word there from Auth.
  `services/auth/src/config.rs` and `services/app/src/config.rs`: add `mail_file`.
  Refuse to start with both forms, or if Auth has neither.
- **Do not change:** deployments. The earlier forms continue to work.
- **Email page:** say that mail is set up from the setting itself, not from Sign.
- **Tests:** both forms refused; a missing or unsafe `mail.json` refuses the start of
  each service; `"disabled"` gives email off in Auth and no Send in Sign; one file
  gives both services the same server.
- **Owner approval:** yes, because it changes Auth.

### M2: The guided stack uses it

- **Depends on:** M1.
- **Scope:** `deploy/compose/desktop-setup.py`, `compose.desktop.yaml`,
  `dev-setup.py`, `DESKTOP.md`, `deploy/firm/backup/stackbackup`. Mount
  `data/mail-config` read-only in `auth` and `app`, also in `admin-link`, and
  writable in `init` and `restore`. Remove `give_mail_to_sign`.
- **Move an earlier stack:** setup does this in the order below. An interruption at
  any point leaves each service with a setting that works. A second run completes
  the move.
  1. Write the password file and `mail.json` in the new folder.
  2. Check the new Auth configuration with Auth, then replace `auth.json`.
  3. Replace `app.json`.
  4. Delete the earlier password files.
- **If Auth and Sign use different servers:** stop before step 1. Show the server and
  sender of each, not the passwords. The person selects the one to keep.
- **Backup:** add `mail-config` to the folder list, before `auth-config`, so that no
  service starts before its mail setting is restored. A backup from before this change
  must still restore, and setup then moves its settings.
- **Tests:** new stack; earlier stack with email, without email, and with different
  servers; an interruption after each of the four steps; restore of an earlier and a
  new backup; `rehearse_pilot_zip.py` and `rehearse_browser.py`.
- **Release note:** make a backup before the update. An earlier version cannot read
  the moved settings.

### M3: The Linux script uses it

- **Depends on:** M1.
- **Scope:** `deploy/linux/install.sh` and its README. Write `mail.json` and the
  password file, and set `mail_file` for both services. On a second run, move the
  settings of an earlier installation in the order of M2.
- **Tests:** the present installation check, plus a check that both services read the
  same file.

## Step 2: change it in the browser

### M4: Use a changed setting without a restart

- **Depends on:** M2 and M3.
- **Scope:** each service reads `mail.json` for each message. This needs no file
  watcher and no signal. If the read fails, the message fails and nothing uses an
  earlier password. If the password file disappears between the two reads, read
  `mail.json` one more time.
- **Auth:** "email is off" is a fixed value at start now. Make it follow the setting.
- **Sign:** mail that is not sent stays in its outbox and goes through the new server.
- **Tests:** change the server between two messages, turn mail on while both services
  run, and make the file unsafe while they run.
- **Owner approval:** yes, because it changes Auth.

### M5: Auth changes the setting

- **Depends on:** M4.
- **Scope:** a page and its POST routes in `services/auth`, on the staff listener
  only. Give Auth, and not the application, write access to the mail folder.
- **Sequence:**
  1. The administrator enters all the settings and uses a passkey.
  2. Auth checks the settings and keeps them in memory, for that session only. A
     restart drops them.
  3. Auth sends a six-digit code to the administrator through the new server.
  4. The administrator enters the code. It expires after 10 minutes or 5 wrong
     attempts.
  5. Auth sends the notice through the earlier server, writes the audit record and
     replaces the setting.
- **Passkey check:** Auth has passkey sign-in and registration, but no passkey check
  for one action. Add it. Bind it to the session, the action and a hash of the
  settings, and let it work one time.
- **Age of the passkey:** accept only a passkey that is not newer than the session. A
  stolen session can add a passkey, but cannot approve a change with it.
- **Limits on the server address:** the page makes Auth connect to an address that a
  person enters. Allow only TLS (`implicit` or `starttls`). Check each address that
  the name gives, and connect to the checked address. Refuse loopback and link-local
  addresses, because the stack's internal services listen on loopback. Allow private
  addresses, because a firm can have its own mail server. Limit the number of tests.
  Show fixed messages, and never text from the server.
- **Audit:** record the test, the change and each refusal, with the administrator and
  the result of the notice. Do not record the password, the code or the server's text.
- **An executable or an earlier setting:** the page shows that the server operator
  controls email, and offers no change.
- **Failure of the last step:** if the audit record cannot be written, do not replace
  the setting. If the replacement fails, record that and keep the earlier setting.
- **Tests:** staff session, no session, no passkey check, a check for other settings
  and a used check are all refused; wrong and expired codes change nothing; a refused
  address gets no connection; a failed notice does not stop the change; the password
  is in no log, page or audit record; an interruption keeps a complete setting.
- **Owner approval:** yes. Do a security review of this PR before merge.

### M6: The Email page and the browser test

- **Depends on:** M5.
- **Scope:** `/app/admin/email` shows the server, port, sender, last success and last
  failure, and a Change link. Add an onboarding item when mail is off. Update
  `DESKTOP.md` and `services/auth/README.md`.
- **Tests:** in `rehearse_browser.py`, change to a second test mail server, sign in
  with a code from it, and check that the earlier server gets the notice. Use the
  keyboard only for one run. Check the page with a small screen.

## Not in this plan

- `deploy/firm` images and `deploy/firm-stack` keep the two earlier settings, which
  the operator writes.
- OAuth2 mail servers and provider APIs.
- A different sender address for Sign.
- Removal of the relay from the Linchpin API.

## Order and size

| Ticket | Depends on | Size | Owner approval before merge |
|---|---|---|---|
| M1 | amendment accepted | small | yes (Auth) |
| M2 | M1 | medium | yes (moves settings) |
| M3 | M1 | small | yes (moves settings) |
| M4 | M2, M3 | small | yes (Auth) |
| M5 | M4 | large | yes (Auth and security review) |
| M6 | M5 | small | no |

M2 and M3 can run at the same time.
