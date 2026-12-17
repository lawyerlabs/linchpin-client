# Recipient relay (staging component, unqualified)

This first-party Go utility uses only the standard library and inherits the
repository root MIT/Apache licences. It binds only `127.0.0.1` and forwards to
one explicitly configured RFC 1918 IPv4 HTTP origin and port. That address
must be the separately bound **recipient-only** Share listener, never the
combined sender/recipient listener. Private-address validation cannot establish
which service is listening; network isolation and configuration verification
remain essential. Do not expose this component based on these tests.

Run locally built binaries with `--upstream http://PRIVATE_IPV4:PORT --port PORT`.
The upstream must not contain credentials, a path, query, fragment or hostname.
The relay allows only Share recipient route shapes and GET/POST methods; it
rejects escaped paths and queries, strips cookies, forwarded-address headers and
Bearer authorization, and forwards recipient Claim authorization. It does not
log requests. Response headers including CSP and range metadata pass through.

Tests use synthetic local HTTP servers: `GOTOOLCHAIN=local go test ./...` and
`GOTOOLCHAIN=local go vet ./...` in this directory. They do not test a deployed
Share service, Tailscale, Funnel, container networking or a signed edge image.
The relay deliberately does not forward client addresses. Share therefore sees
the relay's address, so IP-based limits and claim binding are shared across
recipients; trusted Tailscale proxy address handling requires separate design and
qualification. Signed image integration, topology isolation, actual Funnel
wiring, end-to-end verification and release review are still required.
