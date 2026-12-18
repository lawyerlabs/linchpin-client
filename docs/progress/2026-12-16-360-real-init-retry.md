# #360: synthetic real-Auth initialization retries

At `linchpin-apps-dev` base `5fb0a2c69`, built `linchpin-auth-server` and
`linchpin-share-server` offline with the locked workspace. The reproducible
`deploy/firm/init/rehearse_real.py` invokes the real Auth binary through the
synthetic init role in owner-only temporary directories. It interrupts the role
after the completed bootstrap command and, separately, after the completed
installation command, before their postcondition checks. Retry preserved the
synthetic user and, when already created, the installation identity; another
retry did not invoke Auth again.

Run with a trusted binary built from this checkout:

```sh
python3 deploy/firm/init/rehearse_real.py --auth-server /absolute/path/to/auth-server
```

The five existing synthetic role unit tests also passed. The offline stack
rehearsal built local Auth, Share and Linchpin Web images, verified private Auth
TLS and a stopped Share scratch restore, and restored a rejected Linchpin Web
configuration. These are separate observations, not an Auth/Share archive or an
installer rollback. Its three image manifests were respectively
`sha256:2bf2a84e4569d618f4d0245703f1c0017d5f8ab4febc5cfb96d9671425f34363`,
`sha256:3a02701e604358a6a3b238ff4263b38e38feccce10afab1ed26051c0f0c3cbcd`,
and `sha256:13f5a655696f3bedccbd215db767729451177fb2272e24c11e7fa183a7e99008`.
These are local synthetic builds, not approved releases.

Terra Pi reviewed the retry harness and init role. The harness now uses explicit
checks and describes the interruption boundaries accurately. The role's fixture
inspection does not establish that the HMAC key is usable, and its marker file
sync does not establish directory-entry durability after power loss. Neither is
qualified by this experiment. Crashes inside Auth writes, service authentication
after restore, a retained encrypted archive, consistent coordinated snapshots,
and failed-update state recovery remain unproved.
