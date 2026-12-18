# MCP deferred by owner

The owner deferred MCP from stage 6 deployment scope. Default CLI builds exclude the MCP implementation and report it as unavailable. Its code and tests remain behind the explicit `mcp` Cargo feature for later review; no test is removed to make a check pass. CLI sharing, the browser viewer, and the native app remain in scope.
