# Native Admin Plan and usage fixture

The #249 interface uses the shared task navigation and the existing native
fixture state machine. It shows separate Sign and Share observations, and
makes the unavailability of live reads explicit. The six setup checklist
links remain unchanged. The `plan-usage` command reports the same fixture
states and never requests credentials or changes a plan.

Launch from this worktree with `scripts/cargo-local.sh run --locked -p
linchpin-admin -- --fixture recover`. Choose **Plan & usage**, check synthetic
usage, and retry the simulated failure. For the equivalent headless check,
use `--fixture recover plan-usage --retry`.

The 17 Admin integration tests and scoped Clippy passed on Linux. A native
Xvfb and D-Bus session drove the check and retry by keyboard in light mode
at 1200 × 850 and in dark mode at 390 × 760 with 150% system text. Each of
the four native captures was reviewed alongside its matching AT-SPI tree.
The retry and restored action had real focus, and the compact workspace
scrolled to keep the restored action visible. No human screen-reader session
or Windows/macOS verification was run.

Live plan and usage, activation and replacement, and Sign's desktop allowance
depend on production service admission and authorized product reads. The
interface fixture does not simulate installation activation or consume a
product allowance.
