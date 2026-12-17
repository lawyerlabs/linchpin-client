# Synthetic cutover HTTP fixture

This is a local rehearsal fixture, not a production service. It uses only fixed
IPv4 loopback listeners: app `127.0.0.1:18081` and dependency
`127.0.0.1:18082`. Both ports must be free in the same network namespace.

Exactly one argument is accepted:

- `serve-healthy`: serve app and a healthy dependency.
- `serve-unhealthy`: serve app and a dependency that rejects health checks.
- `probe-live`: check the app's `GET /live`.
- `probe-ready`: check the app's `GET /ready`, which checks the dependency's
  `GET /health` over loopback on every request.
- `readiness-status`: print `ready` for the exact healthy response or `not-ready`
  for the service's empty HTTP 503 response. A CLI, transport or malformed
  response error is not a verified negative readiness result.
- `identity`: print `cutover-http-fixture revision 1` and a newline.

Probes return exit 0 only for HTTP 200 with the exact body `healthy\n`; they
reject redirects, use no proxy, and time out after one second. Failed probes or
listener setup return 1; an invalid invocation returns 2. Only the documented
fixed status and identity output is emitted.
Liveness remains healthy even when the dependency rejects readiness. There are
no configurable endpoints or credentials.

Offline checks: `GOWORK=off GOPROXY=off go test ./...`. To prepare the image
build context on a matching Linux architecture, run
`GOWORK=off GOPROXY=off CGO_ENABLED=0 GOOS=linux go build -o cutover-http-fixture .`.
The Dockerfile copies that local static binary into a scratch image, runs it as
numeric nonroot, and declares no exposed ports. Remove the generated binary
when finished. No Docker orchestration is provided.
