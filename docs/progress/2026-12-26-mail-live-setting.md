# A changed mail setting needs no restart

Auth and Sign read `mail_file` and its password for each message. A change to the
server, or from off to on, takes effect at the next message. If the file is missing or
unsafe, mail is off: Auth offers no codes, and queued notices and Sign invitations
wait. An earlier server or password is never used. The start still refuses a setting
that cannot be used. This is ticket M4 of `docs/plans/one-mail-setting.md`.
