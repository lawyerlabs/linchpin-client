# The guided setup keeps its data in folders

The guided setup of `deploy/compose` now keeps all data in `deploy/compose/data/`, not in Docker
volumes. `linchpin-stack` can copy only folders for a rollback. The user that owns the stack folder
owns the data: `RUN_UID` and `RUN_GID` are now `1000` in `desktop.env`, and setup refuses another user.

Each service can take its own release image from a `LINCHPIN_RELEASE_<ROLE>_IMAGE` value. Without
these values, each service uses `LINCHPIN_IMAGE`, as before. `deploy/firm/Dockerfile` has new targets
`init` and `backup`. The app image
also has the two module paths of the guided setup.

An existing stack needs one move: `linchpin-backup move`, with `compose.move.yaml`. It copies and
compares each file in a separate folder, then puts the complete copy in its place. It includes the Sign
drafts, and does not change the volumes. See "Move the data of an
earlier setup" in `DESKTOP.md`. Setup asks if an installation is new, so that it does not start an empty
stack beside earlier data.

The data must be on a Linux file system. On Windows, that is the WSL file system. Mac is not tested.
