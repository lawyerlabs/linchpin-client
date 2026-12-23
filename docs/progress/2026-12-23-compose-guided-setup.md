# Guided Docker Desktop setup

`docker compose run --rm init` now does the whole Docker Desktop setup: it waits
for the Tailscale device, asks for the settings, and prints the first
administrator's link. It replaces `desktop-config.py`, the manual status checks
and the `init --status` option. `desktop.env` holds the project name and the
Compose files, so the commands need no flags. The sample Compose stack has a new
`admin-link` service. Docker keeps no log of either service.

Tested with a synthetic Tailscale device. A completed enrolment, a real passkey
device and Windows are not tested.
