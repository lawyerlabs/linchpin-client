# Linux agent install

The Linux installer creates the service account before bootstrapping Auth,
uses the shared Cargo target directory, and stages privileged file writes.
It uses Auth's recoverable first-run initialization, enables private admission,
and checks local services and configured staff HTTPS routes before reporting
success. The GitHub install guide covers host preflight and browser acceptance.

An isolated rehearsal using freshly built Auth and app binaries verified a
fresh install, a repeat install, and recovery after incomplete TLS and Auth ID
publication. It also completed synthetic email-code sign-in and reached the
authenticated app over the real loopback services. The rehearsal simulated
privileged operations and Tailscale routing. Live systemd service startup,
tailnet access and mail delivery remain deployment checks.
