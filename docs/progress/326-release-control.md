# #326 release-control foundation

Added the firm-authenticated `GET /v1/firm/release` licensing-authority
endpoint. It serves only a configured pre-signed envelope after existing firm
enrolment admission. Startup rejects an incomplete keyring/envelope pair, an
unknown signing key, bad signature, or a manifest outside the v1 contract.
The authority has no release private key.

The signed manifest fixes product, positive revision, release type and state,
and exactly one digest-pinned GHCR image per fixed firm-stack role. A signed
withdrawal remains readable so an installer can refuse a new update while
leaving its verified stack running. V1 remains explicit firm-admin approval;
installer verification, backup, health check, rollback, rollout control and
offline bundles are intentionally not implemented because no firm setup-stack
owner exists.

Added an internal staff-web firm Sign transport foundation only. It accepts an
opaque already-valid JSON request from a future #278 caller, validates IDs and
HTTPS origin, uses the stored firm credential server-side, adds firm-mode
headers and exact-body snapshot hash, and bounds request/reply sizes. It has
no router, browser surface, or Auth-token forwarding.

## Checks

- `go test ./...` and `go vet ./...` in `ee/services/licensing`: passed.
- `go test -tags integration ./cmd/licensing/ -run 'TestReleaseFeed|TestFirmCheck' -count=1`: passed.
- `scripts/cargo-local.sh test -p linchpin-staff-web --locked`: passed (5 unit, 49 integration).
- `scripts/cargo-local.sh clippy -p linchpin-staff-web --all-targets --locked -- -D warnings`: passed.
- `scripts/cargo-local.sh fmt --all --check`, `gofmt -l ./cmd/licensing/`, and `git diff --check`: passed.
- Independent bounded diff review: no findings.

No release was published, no key generated, no installer/update action added,
and no credentials or non-synthetic fixtures were introduced.
