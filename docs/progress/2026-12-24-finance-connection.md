# Connection for the Finance app plugin

**Issue:** lawyerlabs/linchpin-ops#136. **Decision:** [ADR 0030](../adr/linchpin/0030-finance-app-plugin.md), proposed.

## Done

- **Auth:** the audience `linchpin:finance:staff`, the operations `finance.use` and `finance.administer`, and the list of staff names for the change history.
- **Licence:** the unmetered module `finance`.
- **Plugin service:** one implementation for all app plugins. The replies for Draft did not change. New: the access reply for Finance with the last day of the licence, and the list of people who can open it.
- **Staff application:** the way to `/app/finance`, the menu item, and the administrator pages to activate, approve and enable Finance and to give access.

Without a `finance` part in the settings, nothing changes for a firm.

## Not done

- The signed package of Finance, its installation at a firm and the backup. Finance is a separate download and not a part of the signed release.
- A Finance licence. The licensing service must first know the module.
