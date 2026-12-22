# Synthetic plugin isolation rehearsal

Run on a disposable host with Python 3, Docker Compose, a local Linux container
engine supporting isolated bridge gateway mode, and an already installed
Python image.

```console
python3 deploy/firm/rehearsal/plugin_runner/probe.py python:3.12-slim
```

The launcher writes the desired Compose document atomically to a temporary
local file. On Linux, a fresh runner process opens the owner-only file without
following links, verifies the approved byte digest, and supplies that verified
snapshot to Compose. The proof rejects a symlink and an unmatched digest
before launch. It uses a unique project, uses the
supplied local image ID, and removes only that project's containers and
networks. The fixture publishes no ports and performs no image pulls.

The probe requires a successful request through the fixed allowlist proxy,
a proxy refusal for the unapproved fixture, and failed direct connections to
the synthetic Auth, Share, peer plugin, approved endpoint, and unapproved
endpoint by address. Each destination must answer from its own container
before the negative test. The launcher checks runtime privileges, mounts, and
engine configuration on all fixture containers.

Run passed on Linux with Docker Engine 29.9.3, Compose 5.7.0 and the local
`python:3.12-slim` image. The fixture has no listener on the host.

The production runner's state source and operator approval lifecycle are
still downstream. Qualification still needs host reachability with a disposable host target,
restart after host reboot, and equivalent execution on a disposable Windows
host. This rehearsal is not the one-click install go/no-go decision.
