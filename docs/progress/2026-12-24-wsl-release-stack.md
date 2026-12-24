# Signed release install and update on Linux and WSL

**Issue:** lawyerlabs/linchpin-ops#122

`linchpin-stack` installs and updates a Compose stack from a signed release. See [RELEASE.md](../../deploy/compose/RELEASE.md).

## Evidence, 2026-12-24

`rehearse_release.py` ran on the pilot server (Windows 11, WSL2, Ubuntu 26.04, Docker 29.1.3, Compose 2.40.3), as a separate stack with synthetic schema 4 releases.

The first version of the tool passed each step: install, good update, bad update with rollback, forced stop with `recover`, stop and start. That run compared table structures and marker files, not each saved record.

An independent review then found defects, and the tool changed. The changed tool passed these steps: a bad first installation restores the data from setup, install, and good update. The run stopped there, because Auth adds an audit record at each start and the script did not permit it. The script is corrected.

**Not verified:** a complete run of the rehearsal with the final version.

## Not done

- The plugin service in the guided setup.
- The Windows part: install WSL and Docker, and start the stack after a restart without a sign-in.
- The release feed as a source. This needs protected storage of the firm credential on Linux.
- The encrypted firm backup before an update.
- A restart of the computer during an update. The rehearsal stops only the tool.
- Large data. The rehearsal has only a new stack.
