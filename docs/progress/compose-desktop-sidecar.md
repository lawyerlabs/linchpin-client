# Docker Desktop staff installation

The Docker Desktop path ships as plain Compose and Python files: the
`Dockerfile.desktop` build, the `compose.desktop.yaml` overlay running the
official digest-pinned Tailscale image in userspace with persistent node
state, `desktop-setup.py` for volume preparation and offline Auth bootstrap,
and `serve.json` for the private Serve mounts. Auth and the app share its
network namespace. The overlay publishes no host ports and mounts no TUN
device. Setup is documented in shell/docker compose form in
`deploy/compose/DESKTOP.md`; no PowerShell script is shipped.

PowerShell orchestration was rehearsed with a Docker CLI fixture. A disposable
Linux Docker stack with prebuilt development binaries verified named-volume
initialization, repeat setup, private Auth route denial, and synthetic login
across the sidecar network namespace. The official sidecar booted without
extra capabilities. Windows Docker Desktop, actual node enrollment, real
SMTP delivery, and reboot recovery require a Windows pilot.

The cold Docker release build resolved its pinned bases and prepared the
runtime layer. The bounded rehearsal timed out while Cargo was fetching
Git dependencies, before compiling the release binaries.

Setup settings are now collected by `desktop-config.py`, which prompts on
the terminal and reads the SMTP password without echo, piping JSON to the
setup container — no password appears in command arguments, shell history
or a host file. `prepare_tls` refuses when any existing TLS file is
present instead of regenerating the CA over partial setup state.
`python3 -m unittest discover -s deploy/compose/tests` covers JSON
escaping, prompt handling and the TLS guard.
