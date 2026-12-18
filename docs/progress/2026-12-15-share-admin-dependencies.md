# Share administration integration

Local work for #257 starts at `5f9eb05a0`. Admin uses the shared Auth session
and the private Share listener. Share retains its sender and device state and
checks Auth for each operation; the private listener stays separate from public
recipient routes.

This branch adds an administrator-authorized, paginated active-staff directory
owned by Auth, a Share operator command for immutable installation provisioning,
and installation-scoped Share management routes. Admin supplies its expected
Share and Auth installation IDs, uses the scoped routes, and checks the actor
before and after requests. A misrouted request is refused before an effect.
Existing v1 Share management routes remain available for existing clients.
A different binding or linked history with a missing binding is refused for
operator reconciliation; this is not a clone or restore migration procedure.

Share does not yet serve the agreed synthetic verification operation. Admin
continues to say it is unavailable. The separate disposable verification
fixture does not qualify a deployed Share instance. The scoped-route and Auth
directory contract is documented in the Share administration contract for
service-owner review; no deployment is implied.

## Local synthetic verification

`scripts/test-share-admin.py` uses real local Auth and Share handlers, a
stub mailer and temporary stores. It exercises the operator binding command,
authorized staff lookup, sender list and add, secret-pipe enrolment, device
list and revocation, non-admin denial, wrong Auth issuer, two Share installations
under one Auth issuer, Auth outage and recovery, a proxy-simulated withheld
response after a committed write followed by a fresh read, and Auth account
revocation. The fixtures include no
real credentials or documents.

On Linux, a native walkthrough showed synthetic sender information and then
closed an open Admin workspace after the synthetic administrator was disabled.
Paired screenshots and AT-SPI trees are `/tmp/linchpin-257-ui/senders.png` with
`/tmp/linchpin-257-ui/tree.txt`, and `/tmp/linchpin-257-ui/revoked.png` with
`/tmp/linchpin-257-ui/revoked-tree.txt`. The tree names each sender action.
The staff picker (`people.png`, `people-tree.txt`), adding a synthetic person
(`added.png`, `added-tree.txt`), and the enrolled-device view (`devices.png`,
`devices-tree.txt`) were also captured and inspected in the same directory.
These files are temporary local evidence. An egui test checks keyboard focus
at narrow and wide sizes in light and dark appearance, including 150% zoom.
This is not a human screen-reader qualification;
Windows and macOS builds and human screen-reader sessions were not run.
