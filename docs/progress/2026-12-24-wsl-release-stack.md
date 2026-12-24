# Signed release install and update on Linux and WSL

**Issue:** lawyerlabs/linchpin-ops#122

`linchpin-stack` installs and updates a Compose stack from a signed release. See [RELEASE.md](../../deploy/compose/RELEASE.md).

## Evidence, 2026-12-24

`rehearse_release.py` passed on the pilot server (Windows 11, WSL2, Ubuntu 26.04, Docker 29.1.3, Compose 2.40.3), as a separate stack with synthetic schema 4 releases:

- Install of release 1. A wrong approval name was refused.
- Update to release 2. The data did not change.
- Update to release 3, which damages the plugin database and stops. Release 2 and its data came back.
- Forced stop of the tool during the update to release 4. `recover` brought back release 2. The next update to release 4 passed.
- Stop and start of release 4.

## Not done

- The plugin service in the guided setup.
- The Windows part: install WSL and Docker, and start the stack after a restart without a sign-in.
- The release feed as a source. This needs protected storage of the firm credential on Linux.
- The encrypted firm backup before an update.
- A restart of the computer during an update. The rehearsal stops only the tool.
- Large data. The rehearsal has only a new stack.
