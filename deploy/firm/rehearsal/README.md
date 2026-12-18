# Synthetic signed-stack rehearsals

## Runtime rehearsal using measured local images

`rehearse_signed_local.py --local-builds DIR` uses six already-built local
Linux/amd64 images. It expects `DIR/images.tsv` with ordered or unordered
`role<TAB>disposable-local-tag<TAB>immutable-local-image-ID` rows and
`DIR/archives/<role>.tar` from `docker image save --platform linux/amd64` for
each role. Record IDs from `docker image inspect` when building; the script
independently checks their platform-selected OCI manifest digests against the
archives. It then signs those actual references with the public fixture seed,
verifies the exact envelope in the Rust test-only verifier, and refuses to run
unless the verified rows match the measurements. It never trusts a tag for
execution or turns on pulling.

Supply disposable Auth, linchpin-web and Share images with their normal
entrypoints, a candidate edge image, and the two role-labelled images from
`fixture_roles/launcher.py`. The edge check expects the Share viewer at
`/opt/linchpin/share-viewer`. The already-cached Ubuntu helper specified in
`deploy/firm-stack/rehearse_offline.py` must be available. This uses real local
Docker containers and disposable state, not Docker preview alone. It runs the
fixture roles, a fresh offline Auth/linchpin-web/Share smoke, then an internal
bridge and edge rehearsal against the verified Share image. The latter prints
`NON-READY` when Share is stopped and the recipient relay returns HTTP 502.
Neither role fixtures nor that narrow readiness transition certify the entire
production stack. No public ports, Serve/Funnel, live backup, Windows
installation, updates, or real enrolment are exercised. The runner cleans up
its containers and network; caller-owned build images and archives are retained
unless explicitly removed by their owner.

## Inert render fixture

**Not executable, not ready, and not a deployment authorization.** `plan.py`
prints a fixed JSON design. The opt-in test also renders an image-only Compose
draft with `docker compose config`, never Docker run or pull. It does not
provision a host or connect to a registry. The public test references are
deliberately nonexistent digest references; no production or released image
is accepted. `published` in the synthetic vector is test data, not a release.

The six ordered image references are exactly those in
`linchpin/contracts/firm-apps/fixtures/release-v2-envelope.json`; the source and
public test key are documented beside it. `make_plan(images)` accepts only that
exact ordered list of objects with `role` and `reference`; `validate(plan,
images)` also rejects changes to the entire rendered design, including service
order, ports, bindings, mounts and health. It must not be used to approve an
arbitrary Compose file. The two Tailscale services map to the same signed role.

## Narrow verifier boundary

The opt-in Rust test verifies the exact fixture through the production parser
with the fixed synthetic test key, checks published v2 eligibility, and passes
the verified ordered `[{"role":..., "reference":...}, ...]` list over stdin
to the renderer. It rejects a changed manifest and a wrong key before starting
the renderer. There is no caller-supplied trust key or production trust change.
The planner itself does **not** verify signatures: it compares against the
fixture's exact vector and says `not-verified-by-planner`. The standalone print
command is an unauthenticated draft for review, not a verifier interface.

## Intended topology, not an isolation guarantee

Auth has separate TLS private and staff-facing loopback listeners; linchpin-web
uses the private HTTPS origin and fixture CA. Linchpin Web and the Share sender
listener use different loopback sockets. Share's recipient-only socket is on the
proposed private bridge, and the recipient edge's proposed loopback relay points
only there. No listener is published to the host. The bridge, relay inclusion in
the signed edge image, TLS termination and restrictions have not been built or
verified. In particular a bridge label or RFC1918 address alone proves no
isolation. Do not expose recipient traffic on the basis of this document.

All mount names are placeholders for freshly created, isolated synthetic fixture
directories; they are not resolved or mounted by this tool. The certificate,
key, service credential, installation ID, state and viewer inputs must be
synthetic and generated in a disposable private fixture environment; no real
credentials, client documents, external services or persistent firm data are
permitted. No fixture provisioning or host-path safety check exists here.

Only linchpin-web's existing HTTP endpoint is named, and that probe would prove
only that endpoint, not end-to-end health. Init, backup, edge, Auth and Share
health are unavailable. In particular init has no successful one-shot evidence
and backup has no verified-backup evidence: both are failures for readiness,
not successes. The image-only Compose draft omits commands, mounts, topology and
probes and is not a runnable stack; config rendering reports NON-READY. Missing
signed adapters, fixture provisioning, isolation and truthful probes must be
implemented and reviewed. Restore verification remains required.

Review-only commands (no Docker): `python3 deploy/firm/rehearsal/plan.py` and
`python3 -m unittest discover -s deploy/firm/rehearsal -p 'test_*.py'`.

Opt-in end-to-end config rendering (requires Python and Docker Compose; no daemon,
network, image pull or container execution):

```sh
scripts/cargo-local.sh test -p linchpin-firm-setup --features compose-rehearsal --locked v2_verified_fixture_renders_inert_compose -- --nocapture
```

Future locally built synthetic images could be represented by the SHA-256 of
each actual OCI manifest (not the local image ID or config digest), then placed
in a separate test-signed v2 fixture with the existing synthetic key and checked
through this same parser. Such a change would require an explicitly reviewed
fixture and test update; this fixed-vector draft rejects those digests today.
It must not use a real signing key, enable production pulls, or execute this
image-only draft. Build and inspection procedures must themselves be fixed and
offline before any future execution rehearsal is considered.
