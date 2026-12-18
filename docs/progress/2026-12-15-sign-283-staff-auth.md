# Sign: staff sign-in replaces the shared caller token (#283)

- `staff_service_credential_file` in the plan management config turns on staff
  mode. Native submissions then use Auth admission for `linchpin:sign:staff`.
- The service refuses to start with both staff mode and `SIGNING_CALLER_TOKEN`.
  Draft routes are not served in staff mode.
- The journal binds request IDs to the Auth user ID. It loads versions 1 and 2.
  A version 1 journal stays version 1 until it holds an Auth user caller.
- Plan management accepts `policy_version` 1 or 2 (required since #296).
- An invalid plan management config now stops startup instead of only
  disabling plan management, so a broken staff config never falls back to the
  shared token.

Checks: `gofmt -l .`, `go vet ./...`, `go test -count=1 ./...` in
`services/signing/`. Not run: a live Auth or Documenso instance.
