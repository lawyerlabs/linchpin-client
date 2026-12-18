# Admin Share verification fixture

Part of #222. Checked on the development base `c16aea518`. The native
and headless example use the same disposable loopback Share service,
the existing Share sender client, and the existing recipient client.
The example generates its original synthetic text from the `TEST_FILE`
literal in the example source. It checks recipient completion and exact
file bytes. It takes no firm origin and reports backup and restore
independently as unverified. The normal Admin launch leaves live
verification unavailable until the private contract in #219 is wired.

Formatting and all-target Clippy with warnings denied passed. All ten
Admin integration tests and nineteen Share client tests passed. The
headless example also passed with HTTP proxy addresses set to an
unreachable loopback port and no bypass configured in the environment.
The Admin regression covers an unreachable server, a successful
connection followed by a failed recipient check, and retry recovery.

Linux native proof used the Geist build under Xvfb and an isolated
D-Bus session. At 800 × 600 in light appearance, Enter activated the
focused Share check. Matching screenshots and AT-SPI trees showed the
exact-file result on Secure sharing and the retained result alongside
unverified backup and restore in System & backups. At 570 × 760 in
dark appearance with 150% desktop text size, the same check completed
with a visible focus ring and labelled navigation rail.

The example uses the Share recipient client against the real local
recipient route. Browser qualification for the Share viewer is tracked
in the existing Share evidence. This check does not qualify a live firm,
normal HTTPS or certificates, production staff authorization, backups,
or restores. Windows, macOS and human screen-reader checks were not run.
