# Native Sign development transport dependencies

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

The native submission client reuses locked dependencies already present in this
workspace. The root lockfile change adds Sign's direct dependency references; no
new package version is introduced by the offline workspace update. The existing
Craft revision and provider boundary are unchanged.

| Dependency | Locked version | Declared licence | Use |
| --- | --- | --- | --- |
| `ureq` | 3.5.0 | MIT OR Apache-2.0 | Native loopback HTTP transport, default features off; no TLS/redirect/proxy/retry path in this development mode |
| `base64` | 0.23.1 | MIT OR Apache-2.0 | Encode the exact reviewed PDF in the request |
| `getrandom` | 0.3.4 | MIT OR Apache-2.0 | OS random request correlation ID |
| `zeroize` | 1.9.1 | Apache-2.0 OR MIT | Clear owned caller-credential strings on drop |

Licences were checked against the original installed crate manifests and
`storytold/craft-contrib/standards/licences.md`. Both identifiers are allowed.
These are unmodified dependencies; no upstream source, font or provider code
is copied. Dependency source/checksums remain in `Cargo.lock`; notices remain
applicable. This transport has no production staff authentication or HTTPS
qualification and must not be repurposed as a production credential boundary.
