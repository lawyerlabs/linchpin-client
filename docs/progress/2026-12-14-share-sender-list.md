# Share sender list

Part of #221. The server-local command
`share-server admin --db FILE sender list [--after SENDER_ID]`
returns a bounded page of sender IDs, display names and disable times.
It omits email, enrolment codes and device credentials. Subsequent pages
use the `next_after` cursor until it is null. The command runs through
the existing Share service store. It does not add an HTTP route or change
the database schema. Remote management remains gated on #219.

On Linux at base `c16aea518`, formatting, all-target Clippy with warnings
denied and the locked offline Share server suite passed. The suite ran
eight unit and 57 integration tests. The new test reads more than one
page from an isolated temporary installation, checks stable traversal and
disabled status, and verifies that the JSON projection omits email. Its
sender data is original synthetic text generated in the integration test.
