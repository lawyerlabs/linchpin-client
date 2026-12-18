# AI probe reuses the app CI cache

The AI integration workflow still wrote Rust output to the legacy per-app
`admin` directory. App CI uses the repository's runner-local `native` directory,
so each workflow maintained separate compiled dependencies. The AI workflow now
uses the same `prepare-apps` action immediately before building its probe and
the same two-compiler-job budget. Changes to that action and its cache helper
also select the AI workflow.

Both Go race suites, the native probe build and the loopback TLS integration
command are preserved. Each run still builds/verifies its own revision; there
is no cross-revision binary substitution or concurrent shared directory across
runners. Cargo retains its normal invalidation after source, dependency,
compiler and build-configuration changes. Separate runners can still compile
the same dependencies, and cold/evicted caches still rebuild.

Local validation: Actionlint 1.7.11, all six cache behavior tests, shell syntax,
and whitespace checks passed. Parsed workflow comparison confirmed unchanged
Go/probe commands, permissions, concurrency and existing path coverage.
No product suites or live CI were rerun for this workflow-only change. Actual
wall-time and cache reuse remain to be observed on the runner pool.
