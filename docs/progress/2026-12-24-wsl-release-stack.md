# Signed release install and update on Linux and WSL

**Issue:** lawyerlabs/linchpin-ops#122

`linchpin-stack` installs and updates a Compose stack from a signed release. See [RELEASE.md](../../deploy/compose/RELEASE.md).

## Evidence, 2026-12-24

`rehearse_release.py` ran on the pilot server (Windows 11, WSL2, Ubuntu 26.04, Docker 29.1.3, Compose 2.40.3), as a separate stack with synthetic schema 4 releases.

Commit `313d50a` passed each step, and each saved record was compared:

- A bad first installation: the data from setup came back.
- Install and good update.
- A bad update that damages the plugin database: the old version and its data came back.
- A forced stop during an update: `recover` brought back the old version, and the next update passed.
- Stop and start.

A second review then found more defects in rare cases, and the tool changed again. The result of the final version is in lawyerlabs/linchpin-client#270.

## Not done

- The plugin service in the guided setup.
- The Windows part: install WSL and Docker, and start the stack after a restart without a sign-in.
- The release feed as a source. This needs protected storage of the firm credential on Linux.
- The encrypted firm backup before an update.
- A restart of the computer during an update. The rehearsal stops only the tool.
- Large data. The rehearsal has only a new stack.
