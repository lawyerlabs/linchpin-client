# Connection for the Time app plugin

**Decision:** [ADR 0031](../adr/linchpin/0031-time-app-plugin.md), proposed.

## Done

- **Auth:** the audience `linchpin:time:staff`, the operations `time.use` and `time.administer`, and the list of staff names.
- **Licence:** the unmetered module `time`.
- **Plugin service:** Time is an app plugin. No two apps can share a receipt file or a credential.
- **Staff application:** one connection for Finance and Time, the place **Timesheet**, the app-wide tool **Time**, and the administrator pages.
- **Phone:** a tool with a status, such as a running timer, has a bar above the menu.
- **Installation:** The staff app and Firm Setup accept signed Time packages with the shared Register. Setup keeps a separate service credential for each app across restores.

Without a `time` part in the settings, nothing changes for a firm.

## Not done

- Installation at a customer firm.
- Qualification with a production licence and signed packages.
