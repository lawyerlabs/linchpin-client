# Linchpin design

Staff use only the browser application
([ADR 0028](docs/adr/linchpin/0028-browser-only-staff-app.md)), so this document describes the staff app.
[Native design history](linchpin/docs/ui-foundation/native-design-history.md) keeps the record of the removed native
apps and applies now only to the Firm Setup window.

The staff app uses the browser presentation and accessibility decisions in
[ADR 0014](docs/adr/linchpin/0014-staff-browser-access.md), and the script limits in
[ADR 0018](docs/adr/linchpin/0018-staff-workspace-browser-enhancement.md). See the
[ADR index](docs/adr/linchpin/INDEX.md) for cross-product scope. The
[staff workspace specification](linchpin/docs/staff-web-workspace.md) governs behaviour.

## Look

The owner chose this look on 2026-12-27. It is quiet: tone and space do the work that lines and boxes did.

### Colour

Colours are tokens in `assets/browser-tokens.css`. The native theme in `crates/linchpin-theme/assets/` has the same
values, and a test keeps them equal. Auth, the Share recipient page and the AI console use the same file. Do not write
a colour value in a page, a style rule or a script. The paper of a document and the fields on it are the exception:
they stay light in dark mode, because the document is light.

| Role | Tokens | Use |
| --- | --- | --- |
| Ground | `--surface-canvas` | The rail, the tool strip, and the area behind a document |
| Page | `--surface-page`, `--surface-panel` | Lists, forms and panels |
| Text | `--text-normal`, `--text-muted` | Main text; labels, dates and help |
| Accent | `--accent-text`, `--accent-strong` | Links; the main action and the selected tab |
| Selection | `--state-selected`, `--text-on-selected` | The open place in the rail, and the selected row |
| Status | `--status-*-fg` | Status labels and errors: good, info, warn and bad |
| Line | `--line-border`, `--line-control-edge` | Table rows; the edge of an input |

Text has a contrast of 4.5:1 or more on each surface that carries it. The edge of an input and the focus ring have
3:1. A test in `crates/linchpin-theme` measures them in light and dark. Colour is never the only signal.

### Regions and lines

- **Background separates regions.** The rail, the panels and the workspace have no line between them.
- **A line separates only table rows and tabs.** Do not put a border around a group of text. Use a heading and space.
- **A control has an edge, a group does not.** Inputs keep their edge, because people must see where to type.
- Spacing is 4, 8, 12, 16, 24 or 32 px. Use 24 px or more between groups and 8 px or less inside a group.

### Buttons

| Button | Look | Use |
| --- | --- | --- |
| Main | Solid accent | The one action that moves the work forward. **One for each screen.** |
| Soft | Tinted ground | Search, New, and a form that is not the main task |
| Quiet | No ground until the pointer is over it | Other actions, such as Save draft |
| Icon | An icon only | Previous, next, delete, try again and close |
| Danger | Bad text colour | An action that removes something. A confirmation page follows it. |

- An icon-only button is only for a common action. It has an accessible name, the same words as a tooltip, and a
  44 px target on a touch screen.
- An extra form stays hidden until the person asks for it, for example with **Add recipient**.

### Rows, lists and status

- People, files and fields are plain rows, not cards. The name is first, and the detail is below it in small text.
- A list shows its count beside the title. The search box is above the list.
- A status label has an icon and a word. The icon never replaces the word.
- On a phone, a list shows the date under the name and hides the column titles from view, not from a screen reader.

### Type and icons

- The typeface is Geist, served by the app. The title is 24 px on a list and 20 px above an open item. Text is 14 or
  16 px, and small text is 12 px. A label has the size of the text and more weight.
- Icons are our own paths: 24 by 24 units, a 1.6 stroke, round ends and no fill. Do not add an icon package or a font.

### Settings and messages

- Say each fact once. Identifiers and configuration names are only on **System**, under "Technical details".
- Do not write an internal label such as "(Shown)". Name the person who can act: the reader, "your administrator", or
  "the person who installed Linchpin".

## Panel placement

The staff PWA has four regions. Each region answers one question.

| Region | Question | Collapsible |
| --- | --- | --- |
| Rail | Where am I going? | Yes, to app icons with short names |
| Left panel | How is this task set up? | Yes |
| Workspace | Which item, or the open item | No |
| Right panel | What can I do with the open item? | Yes |

Left and right mean logical Start and End. This rule applies to every staff
app and to Settings. It is a design target and does not claim that each app
conforms. The [prototype](linchpin/plans/prototypes/current/staff-web-workspace.html)
is historical.

### Two states

| State | Rail | Left panel | Workspace | Right panel |
| --- | --- | --- | --- | --- |
| **List:** the user looks for an item | Open | None | Table with sort and filter | None |
| **Item:** the user works on an item | Closed | Task setup | The document or form | Tools for the open item |

The rail starts open for lists and closed for items. If the user changes it,
keep that choice for the session.

### Where an item goes

Ask these questions in order. Stop at the first yes.

1. Does it take the user to different work, such as another app, an area, a
   saved view, drafts, sent items or records? Put it in the rail.
2. Does it choose what the workspace shows inside the open task, such as a page,
   file or section? Put it on the left.
3. Would it stay the same if the user opened another item in this task, such as
   recipients, a message or an expiry date? Put it on the left.
4. Does it describe or change the open item or the selection? Put it on the
   right.
5. Is it a personal or firm-wide default? Put it in Settings.

### Rail

- The open rail shows names. The active app's areas and views sit below its
  name. Other apps stay closed.
- The closed rail shows each app with an icon and a short visible name. The open
  app's areas and views are below it as text, one click away. Do not give them
  icons. Settings places show only in the open rail, because the Settings page
  lists them. The phone bar shows apps only.
- Home is first, and app-wide Search is directly below it. Settings and Profile
  are at the bottom.
- The rail holds destinations, not actions.

### Apps

| App | Rail, below the app name | Left: the task | Workspace: the item | Right: the open item |
| --- | --- | --- | --- | --- |
| Sign | New request, Drafts, Filed records | Tabs: Request (title, message, recipients, order) and Document (pages) | PDF | Field type, assigned recipient, selected field |
| Share | New share, Sent | One panel without tabs: files, message, link settings | File preview | None |
| Draft (proposed) | Documents | Documents in the task, and the details they share: court file, parties, lawyer | Editor | Details for this document, such as the deponent |
| Capture | Recordings | None | The list of recordings; a transcript with playback replaces it | Record is an app-wide tool, with its consent |
| Settings | Sections | None | Form | None |
| Bookkeeping (example of a larger app) | Areas, with saved views below each | None | Bill or invoice | Fields and files |

### Supporting rules

- **Lists are for finding work.** Each row shows a readable name, state and date.
  Never use an internal ID as the name. Design and test lists with 200 items.
- **Review is a step, not a tab.** The workspace shows exactly what will go out.
  The panels stay visible and read-only. The final send or publish action is in
  the workspace header. A change to what will go out still invalidates the
  review. Each send needs its own review; there is no bulk send.
- **The workspace header has one main action.** Other actions look quiet.
- **The right strip has two groups.** App-wide tools, such as Record and later the
  Assistant, are above the separator and stay the same everywhere. Tools for the
  open task or document, such as Fields, are below it. Show a tool only when it
  works.
- **No content means no panel.** Do not fill a side for symmetry.
- **A collapsed side panel leaves an icon strip.** Each icon opens its tab. The
  [staff workspace prototype](linchpin/plans/prototypes/current/staff-web-workspace.html)
  shows both strips.
- **Unfinished work is never hidden, reopened or cleared by surprise.** When it is
  out of view, the rail marks its app and Home lists it under Continue. A command
  that starts new work asks first: continue the named item, or start new. A page
  that cannot open an item says so and does not show an empty form in its place.
- **Each item has one home.** Another panel can show its value, but not a second
  control for it.
- **The left panel has at most two tabs:** one for setup, and one for pages,
  files or documents.

[ADR 0026](docs/adr/linchpin/0026-draft-app-plugin.md) puts all of a document's
fields in Draft's right panel. It governs Draft until an amendment is approved.
