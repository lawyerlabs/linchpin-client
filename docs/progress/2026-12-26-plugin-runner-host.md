# Plugin runner: host isolation and restart after a reboot

Issue: lawyerlabs/linchpin-ops#73. The plugins are synthetic. This is a proof, not production code.

## Commands

```console
python3 deploy/firm/rehearsal/plugin_runner/probe.py python:3.12-slim
python3 deploy/firm/rehearsal/plugin_runner/reboot_proof.py <empty work folder> <cloud image> <published SHA-256> python:3.12-slim
```

## Results on 2026-12-26

| Point | Evidence |
|---|---|
| A plugin cannot reach the host | On a server with 345 host addresses, a normal container reached the host listener 150 times over TCP. The plugin and the proxy reached it 0 times, over TCP and UDP. The result in the virtual machine after a reboot was the same: 0. |
| No container can use the Docker engine (criterion 12) | All 7 containers saw no Unix socket and no engine setting, before and after a reboot. The check found the engine in a control container. |
| Restart after a host reboot | The runner started the approved project after two real reboots, before any sign-in. The containers had no Docker restart policy. |
| No network listener | The runner had 0 listening sockets. The check found the control listener. The engine listened only on Unix sockets. |
| Changed desired state | After a third reboot, the runner refused the state, and no container started. It started the project again after the approved state was back. |

Versions: Docker Engine 29.9.3 and Compose 5.7.0 on the server. Ubuntu 24.04.5, Docker Engine 29.10.2 and Compose 5.8.1 in the virtual machine.

The first run of the reboot proof failed. It counted a scheduled system job as a sign-in. The check now ignores only the lines of `CRON`.

CI runs `probe.py`. It does not run `reboot_proof.py`, because that needs a virtual machine.

## Not proved

- The proxy and all destinations are synthetic. The proof uses no real internet host.
- The rehearsal runner is in the `docker` group. That group has the rights of root on the host. The production runner must be as protected as root.
- A run inside WSL. The production runner also needs a check there before a firm uses it on a Windows computer.
- How an administrator approves a state, and how the app gives it to the runner. That is part of lawyerlabs/linchpin-ops#74.
