# `linchpin-stack` and the mail setting

Issue: lawyerlabs/linchpin-ops#122.

The guided setup now keeps the mail setting in `data/mail-config`, and Auth can write to it. `linchpin-stack` refuses a writable folder that it does not know. Thus it refused to install or update a release in the guided setup.

The tool now copies this folder before an update, beside the other data. A rollback restores it. The test `a_rollback_restores_the_mail_setting` has a failed release that changes the setting.

CI does not run `rehearse_guided_release.py`, so it did not find this fault.
