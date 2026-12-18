# Admin verification

Base: `origin/linchpin-apps-dev` at `4e8b8aed9`. All cases use synthetic
inputs. No firm server, staff sign-in, email delivery, or backup was exercised.

| Surface | Evidence |
| --- | --- |
| Admin Rust package | `cargo fmt --all --check`, `cargo clippy -p linchpin-admin --all-targets --locked --offline -- -D warnings`, and `cargo test -p linchpin-admin --locked --offline`. Four integration tests passed. |
| Keyboard and accessibility | The eframe/AccessKit tests selected the canonical task from the checklist, checked task heading focus, collapsed and reopened navigation by keyboard, checked that hidden Retry left the tree, and confirmed that returning restored the task result. Light and dark were exercised with the same resize scenario and 150% egui zoom. |
| Native Linux | A real eframe window opened under Xvfb. In an isolated D-Bus session with GNOME light and dark preferences and 100% and 150% desktop text scaling, Linux AT-SPI exposed the labelled navigation, checklist and task heading. AT-SPI actions opened System & backups, initiated the synthetic failure, and recovered through Retry. The text bounds grew from 20 to 30 pixels and the tree still reported backup readiness as unverified. |
| Headless command | The executable returned separate unavailable, empty, denied, failed and retried results, with nonzero exits for unavailable, denied and failed. |
| Sign compatibility | `cargo check -p linchpin-sign --offline` and all 23 integration tests from `cargo test -p linchpin-sign --test it --locked --offline` passed after extraction. The original theme logic, Sign layout metrics and asset bytes match the base. |
| CI definition | Validated the scoped Admin and Sign trigger paths, runner, package checks and the manual Admin product option locally. The validator rejected four mutations to the path and package gates. No hosted pipeline was dispatched. |
| Windows/macOS | Manual build and test gates are defined by the separate CI change. No platform runs were executed. |
| Screen readers | Inspected the Linux platform accessibility interface and the AccessKit tree. No end-user screen reader session was run. |

Each Linux screenshot was captured with a matching AT-SPI tree. The Linux
evidence establishes functional native operation and accessibility roles and names. Visual acceptance, Windows and macOS
native proof, and screen-reader qualification are still open.

The Unified layout correction was compared side by side with the approved prototype
at 1320 × 820. The native workspace uses the same Craft icon-only strip as Sign
for Start and End views. Task navigation and firm setup are at Start, the raised
center surface holds the active task, and System & backups has an End pane
with Service check and Backup evidence views. The native 520 × 820 capture
with 150% desktop text scale shows the two rails around the task. The End pane
replaces the task when opened at that size. Keyboard coverage verifies that the
selected End view survives collapse and that returning preserves task state.

Sign and Admin now use `crates/linchpin-workspace` for native workspace
placement and controls. The [shell handoff](../../crates/linchpin-workspace/README.md)
documents the boundary and how to add another consumer. On the shared shell,
all four Admin integration tests, five Sign unit tests and 23 Sign integration
tests passed. The Admin resize test verifies that focus moves from the End
pane to its rail. All-target Clippy passed for both apps and the shell. The
Sign library compiled for WASM. Native Linux light and narrow dark captures
were reviewed with their matching AT-SPI trees after the fixture Retry.

### Shared shell behavior decisions

Admin uses the same minimum primary width as Sign: 24 body-text units.
At 100% text size, expanded navigation reserves 288 logical pixels and the
primary task reserves 384, so the narrow layout now starts below 672 pixels
rather than below 576. The Admin resize regression exercises a width inside
that changed band.

The shared shell now tests that a nonzero details scroll offset survives a
move into the center. The compact details heading stays outside the
persistent body scope and the scroll area has an explicit salt. The compact
End rail keeps its information icon, and ordinary pane toggles use chevrons.
Shared header spacing and the active underline use the Craft tokens. The
288 and 320 logical-pixel pane proportions come from the Unified reference.

### AI activity on the Unified workspace

On base `897db340b`, all five integration tests passed with
`cargo test -p linchpin-admin --locked --offline`. The AI activity test uses
Tab and Enter to open the child task and verifies focus on the child heading
and the parent heading on return. The default app reports the task as
unavailable without shared Auth and an AI service connection.

`cargo run --locked -p linchpin-admin` launches the workspace. The native Linux
checks used a real eframe window under Xvfb. Paired screenshots and AT-SPI
trees show the wide light window at 800 × 600 and the compact dark window at
570 × 760 with 150% system text size. The AI activity heading measured 24 px
high in the wide tree and 36 px in the compact tree. The compact rail exposed
the named tasks, including Activity & audit. The unavailable message wrapped
and the Back button remained reachable. AT-SPI actions verified return to the
parent task in both appearances.

Windows/macOS builds and interactive screen-reader checks for AI activity
remain outstanding. The local service tests use a synthetic authority and a
temporary TLS listener. They do not establish a native Admin session or a
production service connection.

### Synthetic AI activity

The explicit `--fixture recover` mode exercises a failed load, retry and
retained provider and workflow records. The fixture test also covers denied and
empty responses, real focus on Retry and the load button, and retention across
navigation and compact collapse. The default path still reports unavailable.

The Linux fixture run opens AI activity in the Unified shell under Xvfb and
uses AT-SPI to load, retry and return to Activity & audit. The paired
screenshots and trees show light appearance at 1320 × 820 and compact dark at
570 × 900 with 150% desktop text size. Both trees expose the fixture notice,
the activity entries and the return action. This run uses in-process fixtures.
It does not connect the native app to the Go service.

The recovery fixture now renders through the bounded service-response decoder.
The decoder test checks the omitted synthetic stream, UTC normalization with
nanosecond input, malformed or excessive records, and rejection of additional
fields and unknown actions or providers. The Linux capture was repeated
with decoded timestamps in both layouts, with the matching AT-SPI headings
and data inspected.

The Go TLS probe also drives the native task through the egui/AccessKit
harness with the real HTTPS client and an explicitly synthetic session.
It verifies the returned provider event, clears visible records on session
replacement, and releases an already completed read after its session was
replaced. The denied replacement session never receives those records.
Clearing the reader returns the task to unavailable. This is a local
cross-language integration check. The standard desktop launch still needs
shared Auth, and the harness does not exercise an end-user screen reader.

### Native model configuration

AI model configuration is a read-only child of System & backups. The Linux
window showed its unavailable state at 1320 × 820 in light appearance and
at 570 × 760 in dark appearance with 150% desktop text size. Both screenshots
were paired with AT-SPI trees exposing the task heading, availability message
and Back action.

The separate loopback TLS probe uses the actual Go model endpoint. The native
egui/AccessKit harness checks the approved catalog and assignments with
connected and disconnected provider bindings. It verifies that after a staff
session change, the denied replacement cannot see either the old model
configuration or the old activity records. The standard launch leaves the
model screen read-only. The synthetic probe explicitly installs a stub-backed
test operation and exercises authorization, the simulated outcome, and
discarding a pending result after model reload. The harness does not exercise
production sign-in or an end-user screen reader.

### Native provider connections

The Linux desktop capture shows the unauthenticated state in light appearance
at 1320 × 820 and dark appearance at 570 × 760 with 150% desktop text size.
Both images were checked alongside AT-SPI trees exposing the task heading,
unavailable message, and Back action.

The loopback TLS probe uses synthetic staff identities and the existing Go
provider-read endpoint. It exercises an empty installation, keyboard recovery
after service unavailability, retained results after navigation and enlargement,
and removal of results after the session changes to one denied provider access.
Human screen-reader testing and Windows and macOS builds remain separate.

### Integrated Linux checkpoint

At `e34ea01c8`, formatting, strict all-target Clippy and all ten integration
tests across `linchpin-admin` and `linchpin-workspace` passed. The tests use
nine Admin cases and one shared-pane regression. The Go suites and the
native loopback TLS probe also passed. The exact commands for the Go suites
and probe are in the [AI integration notes](../../ee/services/ai-workflows/INTEGRATION.md).
The native TLS probe is run explicitly on Linux. The model-test scenario checks
the native focus sequence from the load action to Back and then to the model
test. Enter on that focused test produces the expected simulated result or
stale-result message over loopback TLS. The probe holds the result to verify
that focus stays on the busy control, a second Enter cannot start another
test, and completion preserves focus when the user moves to Back.
Admin CI runs the Rust package checks. The separate
[AI workflows job](../../.github/workflows/ai-workflows.yml) runs formatting,
both Go race suites, and the native loopback TLS probe. All steps passed on
`a6188c8a7` before the workflow landed in #211.

### Native synthetic model-test outcomes

The Linux desktop displayed a completed simulation at 1320 × 820 in light
appearance and at 570 × 760 in dark appearance with 150% text scaling. In
the narrow view, scrolling brought the selected model's action and result
into the same viewport. A separate wide capture showed the reload guidance
after a catalog change invalidated the pending result. Each screenshot was
paired with inspection of the AT-SPI tree for the task heading, synthetic
service label, selected model action and matching result.

The capture launcher used the normal native Admin app and the existing
Go `TestSyntheticRuntimeMux` loopback TLS fixture. It supplied the same
synthetic model reader and test operation as the automated probe. No
production configuration was used. This verifies rendered Linux states and
accessibility roles and labels. Human screen-reader behavior remains open.

### Service availability after the Geist update

The Linux build at `b21c32b9e` opened a native 800 × 600 light window in
an isolated Xvfb and D-Bus session. Launch with
`cargo run --locked -p linchpin-admin -- --fixture recover` and open
System & backups. In the capture, AT-SPI placed real keyboard focus on
Check service availability. Sending a native Enter event showed the failure
and moved focus to Retry. A second Enter showed that the synthetic Sign and
Share services responded and returned focus to Check service availability.
The screenshots were inspected with their matching AT-SPI trees. Both
states identified the fixture and showed backup readiness as unverified.

The same executable's `service-availability` command returned distinct
messages for unavailable, empty, denied and failed checks. The respective
exit codes were 1, 0, 1 and 1. Running with `--fixture recover` before the
command and `--retry` after it reported both attempts and exited 0.

This capture refresh covers the light service-availability task. Compact
dark layout and enlarged text were exercised separately for the AI model
task. Windows and macOS builds, human screen-reader testing and visual
acceptance remain open.

### Share verification through shared Auth (#257)

The local Linux rehearsal ran isolated Auth, Share and Admin processes, a
stub mail delivery program, synthetic staff and a test TLS edge. The native
Admin window ran the built-in Share check in a 1320 × 820 light view and a
390 × 650 dark view with 150% desktop text scaling. Each ready and completed
capture was paired with its AT-SPI tree. Keyboard activation ran the check;
the completed trees show focus returned to **Run synthetic Share check**,
the recipient and storage observations, and backup and restore as unverified.
The test viewer assets were synthetic stubs; the check exercised recipient API
completion and byte comparison, not the browser viewer.

The same rehearsal exercised an authorized check, direct non-administrator
denial, a wrong Share installation, Auth outage and recovery, Auth revocation,
and a withheld result without an automatic retry. It verified that the test
did not consume the creation allowance and that audit entries mark the run as
synthetic without recording its file, link or credentials. Store-level tests
also exercised a full Free allowance, expired effect gate, ID reservation,
disclosure denial and cleanup after a restart. Reproduce with the synthetic
Share admin rehearsal from the full source checkout (with its optional
`--native-evidence` argument) under an isolated Xvfb display; see the Admin
README for its inputs.

Linux AT-SPI inspection is not a human screen-reader test. Windows and macOS
builds, hosted platform checks, the real browser viewer and visual approval
were not run as part of this rehearsal.
