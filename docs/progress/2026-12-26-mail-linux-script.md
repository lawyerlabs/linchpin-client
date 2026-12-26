# The Linux installation has one mail setting

`deploy/linux/install.sh` writes the mail setting to `/var/lib/linchpin/mail`, and Auth
and the app read it there with `mail_file`. A repeated run moves the settings of an
earlier installation. If Auth and Sign use different servers, the operator selects one
with `MAIL_SETTING`. This is ticket M3 of `docs/plans/one-mail-setting.md`.

The tests in `deploy/linux/tests` are not part of a CI workflow.

A repeat run of `install.sh` now also works on Ubuntu 26.04. There, `test -r` refused root
the key of Auth, and the script stopped at the TLS check.
