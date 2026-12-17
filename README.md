# Linchpin Core

Source snapshot for the synthetic Windows pilot. This pilot is for synthetic data only. The local Share server is distributed separately as an official image.

See `deploy/firm/windows/PILOT.md` for pilot setup.

The public workspace's tests do not cover every Share integration. Tests that compile against the proprietary Share server remain in the private integration workspace, including the Share client, CLI and app commands, and the Admin verification fixture. A successful public test run does not establish their results.
