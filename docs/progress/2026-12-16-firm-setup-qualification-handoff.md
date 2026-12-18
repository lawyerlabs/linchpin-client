# Firm setup: synthetic milestone complete, pilot installer pending

[#326](https://github.com/lawyerlabs/linchpin-dev/issues/326) remains the release-control tracker. The synthetic implementation milestone is complete: [#352](https://github.com/lawyerlabs/linchpin-dev/pull/352) merged the verifier foundation; [#363](https://github.com/lawyerlabs/linchpin-dev/pull/363) merged the signed-stack rehearsal and confirmed preparation; [#367](https://github.com/lawyerlabs/linchpin-dev/pull/367) merged the disposable apply and recovery rehearsal. The administrative closure of #342–#344 was not acceptance of a production installer.

The native `linchpin-firm-setup [--status] [--candidate ENVELOPE.json]` app remains read-only. It reports prerequisites and verifies a candidate envelope. It does not enrol a host, pull images, install or update a stack, or restore service state. The merged preparation and cutover libraries and fixture drivers are development evidence, not an operator install entry point. The [Stage 4 rehearsal](2026-12-16-firm-stage-4-cutover-rehearsal.md) verified rollback with fixed fixture data, not recovery of actual Auth or Share state.

## Next acceptance: a supported-host pilot installer

1. Qualify the read-only Windows prerequisites (#340), protected enrolment and credential handoff (#341), and the Windows install and recovery path (#345). Unknown prerequisites, unqualified storage, and the deferred second-account test are not passes.
2. Under #360, provision Auth and the firm services with real init and private TLS, qualify Tailscale onboarding and ingress, and verify a **retained** restore of actual Auth and Share service state populated with synthetic data. Use a supported Windows test host and exact signed staging images. An operator must be able to confirm installation, see meaningful readiness, and recover from a failed update without replaying an interrupted apply.
3. Hosted signing is required for the first production release. Staging under #369 already proved the service bring-up, contained invitation, isolation, and outage and restart behavior. Verified filing waits on #122; rollback between approved image digests waits on a second approved build. Do not repeat qualified staging setup just to close the installer milestone.

A joint pilot must prove installation through staff sign-in, signing and verified filing with synthetic data. Production feed activation, public ingress, real credentials, and rollout remain separately approved operations. No deployment or qualification result is added by this handoff.
