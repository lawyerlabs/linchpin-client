# One command for the guided setup

In the first pilot, a person had to edit `RUN_UID`, and Docker stopped because a network range was not free. Setup runs in
a container after Docker makes the networks, so it cannot find an overlap.

`sh setup.sh` runs on the computer. It checks Docker, sets the user, and on a new installation selects a free
`SHARE_NETWORK`. Then it runs `init` and starts Linchpin. It does not start Linchpin after a failed setup.

- It compares the range with the Docker networks and the routes of the computer. On a Mac it compares only the Docker networks.
- It never changes the range of an installation that has data or networks. It then changes `RUN_UID` and `RUN_GID` only if
  `RUN_UID` is not the current user. Another group would make Docker ask to delete the volumes in memory.
- It refuses root. The guide now tells how to give a user permission for Docker, in place of `sudo` before each command.

`test_setup_script.py` runs the script with synthetic `docker` and `ip` commands. `rehearse_pilot_zip.py` runs it on an
installed stack.
