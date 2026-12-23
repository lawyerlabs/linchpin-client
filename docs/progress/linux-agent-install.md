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

## Upgrade and re-run compatibility (reviewed, not exercised live)

Compared with the installer on `origin/dev` at the time of porting. Existing
installs were not modified.

- `PREFIX`/`DATA`/`CONF` overrides are dropped: paths are hardcoded at
  `deploy/linux/install.sh:30-32`. The systemd units already hardcoded
  `/opt/linchpin/bin` and `/etc/linchpin/*`, so custom `PREFIX`/`CONF` were
  already inconsistent with the units; a custom `DATA` (Auth
  `data_directory`) is now silently ignored and the installer writes to
  `/var/lib/linchpin` instead.
- The app credential moved from `$CONF/linchpin-app-credential.hex` to
  `$DATA/auth/linchpin-app-credential.hex` (`install.sh:39`). Re-running over
  an old install is safe while `linchpin-app.json` exists, because the
  minting guard (`install.sh:147`) skips minting and the old config keeps
  pointing at the old path. Deleting `linchpin-app.json` while the old
  credential remains mints a second credential and orphans the first.
- Existing `auth.json` and `linchpin-app.json` are preserved
  (`install.sh:164`, `:205`); an existing `auth.json` also pins `FIRM_HOST`
  to its hostname (`:69-75`). SMTP passwords are only copied into
  `$CONF/smtp-password` when `auth.json` is first created (`:166-175`).
- TLS regeneration now keys off `auth-cert.pem` only (`:115`), not
  `ca.pem` as before: a missing `ca.pem` with a present cert fails
  `check-config` instead of regenerating; a missing cert regenerates the
  whole CA and certificate consistently at the same paths.
- Fresh TLS keys install as `ca-key.pem` root-owned 0600 and
  `auth-key.pem` service-user-owned 0600 (`:123-124`); the old
  `chown -R` of `$DATA`/`$CONF` is gone. Re-runs over old installs keep the
  previous ownership; fresh installs rely on the explicit per-file modes.

## Upgrade hazards addressed

The `PREFIX`/`DATA`/`CONF` overrides documented by the previous installer
are now explicitly rejected (non-default values die before `sudo`, builds
or state changes) instead of being silently ignored, because the systemd
units use fixed paths. A legacy app credential at
`$CONF/linchpin-app-credential.hex` with no `linchpin-app.json` now stops
the installer instead of being silently orphaned by minting a new
credential. TLS state is checked as a set: any present-but-partial or
unreadable `ca.pem`/`ca-key.pem`/`auth-cert.pem`/`auth-key.pem` refuses
without regenerating, so an existing CA is never overwritten. Guards are
covered by the mock-based, non-invasive harness
`deploy/linux/tests/install-upgrade-guards.sh` (stubbed commands and a
fake filesystem root; no real install, service, container or live data).
