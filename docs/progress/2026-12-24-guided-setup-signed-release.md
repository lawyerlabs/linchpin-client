# Guided setup from a signed release

Part 3 of the External Plugins setup, step d.

- `linchpin-stack` accepts the guided setup: its host names, sockets in memory, owner rights for
  `init`, `backup` and `restore`, and the start commands of the plugin service and Draft.
- New command `linchpin-stack prepare`. It checks and pins the images before setup or a restore, so
  that both run from the signed `init` and `backup` images.
- `auth`, `app`, `share`, `plugins` and `draft` of the guided setup have health checks.
- `recover` removes stopped containers first. A power loss while Docker Compose replaces a container
  leaves two containers of one service, and the next start failed.
- `rehearse_guided_release.py` tests setup, installation, update, rollback, power loss, backup and
  restore with real containers and synthetic Tailscale devices.

Not done: a real Tailscale device, activation against the licensing service, a published release, and
the Tailscale image of the release.
