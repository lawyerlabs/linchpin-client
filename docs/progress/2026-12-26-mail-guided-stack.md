# The guided stack has one mail setting

Setup writes the mail server and its password to `data/mail-config`, and Auth and the
app read them there with `mail_file`. A new run of setup moves the settings of an
earlier stack; if Auth and Sign use different servers, the person selects one. Backups
now have version 3 and include the folder. Backups of versions 1 and 2 still restore.
The dev stack uses the same setting. This is ticket M2 of `docs/plans/one-mail-setting.md`.

Release note: make a backup before the update. An earlier version cannot read the
moved mail settings.
