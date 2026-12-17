# Synthetic readiness experiments — deployment is not ready

This directory is a fixed, offline evidence exercise, **not a deployment
probe, installer, health endpoint, or authorization to cut over**. It accepts
no endpoint, credential, fixture path or other command-line inputs. Never use it
against a real firm. Run from this checkout on Unix with trusted local tools and
cached dependencies:

```
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s deploy/firm/readiness -p 'test_*.py'
PYTHONDONTWRITEBYTECODE=1 python3 deploy/firm/readiness/evidence.py
```

The evidence runner uses the local Auth `check-config` command on a generated
fixed valid configuration and a rejected wildcard-bind variant; this is local
syntax/policy validation only, not an Auth connection. It runs the existing
linchpin-web `/health` and Share recipient routing tests (the latter includes
viewer boot and sender-enrol refusal). It also runs the existing synthetic init
role tests, which use a fake Auth command, and the fixed age backup library
tests. These checks are independent fixtures, not an integrated stack. They do
not establish a successful initialization or a verified operational backup.

The additional HTTP model creates its own loopback-only ephemeral server and
uses fixed requests and bounded 4096-byte response bodies with a one-second
socket timeout. It proves the probe model returns non-ready on a simulated
viewer dependency outage even while `/health` stays live; it does not exercise
a real dependency outage. The server is a fake, not either application. Its
sender check requires a 404, not an arbitrary error. No caller-provided target,
DNS, redirects, credentials, Docker, Tailscale, or external service is used.

Each fixed child command is capped at 240 seconds (init at 60), with stdout and
stderr discarded rather than buffered or logged. On timeout its process group
is killed. Cargo and Go dependency fetching are disabled; missing tools or cache
are failures, not evidence of readiness. The JSON reports fixture-check results
only. Exit 0 means those checks passed, **not** that the deployment is ready.
`authenticated_in_namespace`, `qualified_init`, `qualified_backup`, and
`deployment_ready` always remain false: no authenticated namespace operation,
real init verification, backup qualification, actual outage, TLS/edge
isolation or end-to-end service readiness is established here. `/health` is
only liveness; it cannot stand in for any of those missing observations.
