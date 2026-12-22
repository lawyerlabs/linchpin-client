# Shared synthetic MCP acceptance

Run `scripts/cargo-local.sh test --locked -p linchpin-mcp-admission --test it shared_connector_acceptance`.
The existing MCP CI group runs this test with the rest of the crate's integration tests.

Use `AuditedMcpClient` as the outbound client for connector integration. The
harness exercises allowed, unadmitted, revoked, unavailable and unknown-tool
calls through the same client and an in-process HTTP stub. The stub response,
credentials and request arguments are original synthetic data generated in the
test. The harness checks the six audit fields on each actual attempt.

This covers the shared client boundary. Connector-specific and deployed-app
evidence remains to be added to the respective connector issues before closure.
See [lawyerlabs/linchpin-ops#58](https://github.com/lawyerlabs/linchpin-ops/issues/58).
