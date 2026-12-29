# Staff app: a handle for the rail, and Plugins only where one works

- A handle halfway down the edge of the rail opens and closes it. It replaces the icon beside the logo, which looked the
  same as the control of the left panel. The phone bar did not change.
- The icon strips have no open control of their own. Each icon in a strip already opens its panel.
- The right panel has no row of tabs beside its strip. Its title is the name of the open view. A phone still shows tabs.
- Closing Record brings back the panel that Record closed, such as Fields. A panel that was closed before stays closed.
- Sign and Share show **Plugins** only to a person who has a plugin for that app. The page opens first and asks after
  that (`GET /app/plugins/api/apps`), so a slow plugin service does not delay it. After a fault, Plugins stays hidden.
- The page of a plugin shows Draft in the menu again. Before, the dot in the ID of a plugin stopped the menu check.
- "Plugins for Sign" does not tell an administrator to give access when their plugins do not work in Sign.
- `DESIGN.md` has a "Plugin pages" section: the contents of each region, the states and the markup that a page needs.
  `AGENTS.md` sends agents to it.
