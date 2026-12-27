# The pilot stack survives a restart of its Tailscale device

The staff device held the network that Auth, the app and Share use. When only that
container restarted, the programs stayed on the old network. Staff could not open
Linchpin, `docker compose ps` showed each service up, and `docker compose up -d`
did not repair it.

A separate service, `net`, now holds the network and does nothing else. The pilot
rehearsal restarts the staff device and checks that Auth and the app still answer.

The rehearsal uses a synthetic Tailscale device. A real device was not tested.
