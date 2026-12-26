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

The probe also opens a listener on every address of the host, for TCP and UDP.
Each host address must answer from the host. A container on the default bridge
must reach the listener. The plugin and the proxy must not reach it at any host
address or bridge gateway.

Each container must see no Unix socket and no engine setting. As a control, the
same check must find an engine socket that is mounted into another container.

The production runner's operator approval lifecycle is still downstream. This
rehearsal is not the one-click install go/no-go decision.

## Restart after a host reboot

`reboot_proof.py` starts a disposable virtual machine, installs Docker Engine and
a rehearsal runner as a systemd service, and reboots the machine three times. It
needs `/dev/kvm`, `qemu-system-x86_64`, `cloud-localds`, `ssh`, 2 virtual CPUs and
2.5 GB of memory. The machine downloads Docker packages from the official
repository.

Download an Ubuntu cloud image and its published checksum list first. Check the
signature of the list.

```console
python3 deploy/firm/rehearsal/plugin_runner/reboot_proof.py \
    <empty work folder> <cloud image> <published SHA-256> python:3.12-slim
```

The proof requires these results:

1. After a reboot, the runner starts the approved project before any sign-in.
   Docker has no restart policy for the containers.
2. The runner has no listening socket. A control process shows that the check
   finds a listener.
3. All isolation rules above still apply after the reboot.
4. If the desired state changes and the approval digest does not, the runner
   refuses it after a reboot, and no container starts.

There is no Windows part. Windows is only a host for WSL (ADR 0015).
