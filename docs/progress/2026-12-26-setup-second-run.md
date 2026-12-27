# A second run of the guided setup

The second run of `docker compose run --rm init` stopped with `PermissionError: '/instance/plugins/canlii'`. Setup looked in the
private CanLII folders as root, but its container has no right to open a folder of another user. Thus an existing stack could
not get the CanLII backend, and no stack could change its settings.

Setup now opens these folders as the user of the stack. It still gives the empty folders that Docker made to that user.
`rehearse_pilot_zip.py` runs setup a second time.
