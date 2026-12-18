# #326: Signed digest to running container, offline

Linux Docker 29.9.3 / Compose 5.7.0: `deploy/firm-stack/rehearse_signed.py`
booted Auth, Staff Web, and Share plus two offline namespace holders. The
rehearsal built six local manifests, signed their exact digest references with
a throwaway key, verified v2 with the licensing authority code, and rendered
and applied Compose with local references to those immutable digests. Docker
reported the matching image IDs for all five running containers at startup
and after the Staff Web configuration rollback. All three application probes
responded. The Go test refused altered signed bytes and the launcher refused a
validly signed but mismatched local image. Go tests and vet, the original
unsigned Docker rehearsal, and all three topology preview tests also passed.

The two edge images were offline stand-ins using the same signed digest;
init and backup were signed non-runnable fixtures and did not start. This does
not qualify the production-built images, registry pulls, actual Tailscale or
private Auth TLS in the signed run, or Windows installation. The existing
private-TLS worktree was not used as a source or modified. No release images
were pulled or pushed, no live feed was used, and no real service was exposed.

## Candidate roles rerun

The optional `--candidate-role-images` run passed the digest-to-container check
for all seven services at startup and after restoration of the Staff Web
configuration. It used the existing candidate source from
`feat-firm-setup-verifier` without modifying that worktree: the exact edge
Dockerfile with its pinned upstream Tailscale 1.106.6, a local image containing
the real Rust init preflight, and a local image containing the candidate Go
backup fixture test executable. The edge's pinned public build inputs and the
backup module's locked dependencies were obtained for these local builds. No
firm release images were pulled or published.

Both isolated edge processes started `tailscaled`, and the recipient ran its
loopback relay, with no network, enrolment, or Funnel. Init ran the expected
`NotReady` exit (`3`). Backup ran its fixed synthetic test suite and exited `0`.
These are executable candidate artifacts, not a green production readiness
result: real provisioning, live-data backup, edge routing, and Windows setup
remain unqualified.
