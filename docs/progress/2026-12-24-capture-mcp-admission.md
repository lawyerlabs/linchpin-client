# Capture MCP: no self-admission, roots enforced, shared protocol server
`capture-mcp` read its policy and "credential verified" facts from environment variables, so its launcher could admit itself. Those variables are gone. ADR 0010 has not chosen an agent credential, a verifier or a policy file location, so **every session is now refused** with `unavailable: credential_unverifiable`. Capture is also not yet a product in the admission contract.
- Both automation roots are required, and `CAPTURE_DB` must be inside the read root.
- Each admission decision writes the contract's access event as one JSON line on standard error. This is not a durable audit log; the event store is still open.
- The contract's `vectors/basic.json` runs against Capture's own admission call.
- The protocol now comes from `craft-mcp-server`: notifications get no reply, and failures are JSON-RPC errors or `isError` results.
- `capture_search` returns JSON hits with the session's recording start and transcript creation times. Capture stores no word or segment times, so the position within a recording is not available.
Tests use synthetic data. Serving after admission is tested through the library only, because the binary cannot admit a session. See lawyerlabs/linchpin-ops#17, #31 and #55.
