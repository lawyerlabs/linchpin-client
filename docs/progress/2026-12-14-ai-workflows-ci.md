Register the two AI workflow Go modules and the native Admin loopback TLS
probe in a dedicated Linux local-runner job. The job uses the nested module's
Go pin and requires the Rust probe explicitly. Its pull-request trigger is
scoped to the combined apps branch and paths that can affect the checks.
The CI change depends on the #189 source branch introducing both Go modules
and the native probe.
