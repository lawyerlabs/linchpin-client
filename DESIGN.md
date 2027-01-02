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

The owner approved one version of each component for all four browser surfaces on the same day: the staff app, Auth, the
Share recipient page and the AI console. These rules are the target. The staff app changes first, and the other three
follow in their own change. Until then, a page can differ from a rule here.

### Colour

Colours are tokens in `assets/browser-tokens.css`. The native theme in `crates/linchpin-theme/assets/` has the same
values, and a test keeps them equal. Auth, the Share recipient page and the AI console use the same file. Do not write
a colour value in a page, a style rule or a script. The paper of a document and the fields on it are the exception:
they stay light in dark mode, because the document is light.

The brand colours are those of the logo and the Linchpin website. The owner chose them for all surfaces on 2026-12-28.

| Brand colour | Value | Use in the app |
| --- | --- | --- |
| Navy | `#1a3a5c` | The main action, the selected tab, and the text of a selected row |
| Blue | `#0e5a96` | Links, icons, information and the focus ring |
| Orange | `#e08a1e` | The logo only. It is too light for text on white (2.7:1) |

On a dark ground, navy and blue do not show. There, both become the lighter blue `#8dbfe8`.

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

### Catalog and checks

`scripts/catalog.sh` shows the parts of the staff app from the real code, in light, dark, tablet width and phone width.
Look there before you make a new part.

- Get buttons, messages, form fields, lists and status labels from `services/app/src/router/ui.rs` and `icons.rs`. Do not
  write their markup in a page.
- Add a new part to `parts` in `services/app/src/router/catalog.rs`, with its classes and an example.
- `services/app/approved-look.txt` holds a mark for the look of each part. When a look changes, its test fails and names
  the part. Look at the part in the catalog. When the owner approves it, run
  `APPROVE_LOOK=1 cargo test -p linchpin-app each_look_is_approved` and commit the file.

The tests in `services/app/src/router/catalog/rules.rs` fail for a button or a colour that is written by hand, for a part
that is not in the catalog, and for a look that is not approved.

### Regions and lines

- **Background separates regions.** The rail, the panels and the workspace have no line between them.
- **A line separates only table rows and tabs.** Do not put a border around a group of text. Use a heading and space.
- **Make editable controls identifiable.** Use a fill, a chevron or an edge appropriate to the control.
- Spacing is 4, 8, 12, 16, 24 or 32 px. Use 24 px or more between groups and 8 px or less inside a group.

### Buttons

| Button | Look | Use |
| --- | --- | --- |
| Main | Solid accent | The one action that moves the work forward. **One for each screen.** |
| Soft | Tinted ground | Search, New, Save draft, Sign out, and a form that is not the main task |
| Quiet | No ground until the pointer is over it | Other actions, such as Add recipient or Reset to default |
| Icon | An icon only | Previous, next, delete, try again and close |
| Danger | Bad text colour | An action that removes something. A confirmation page follows it. |

- An icon-only button is only for a common action. It has an accessible name, the same words as a tooltip, and a
  44 px target on a touch screen.
- A button is 36 px high, or 44 px on a touch screen, with 14 px text and 12 px of space at each side. This is also true
  in a phone header.
- A settings page with several forms has one main button at most. The other forms use a soft button.
- An extra form stays hidden until the person asks for it, for example with **Add recipient**.

### Quiet controls and active states

Give every control room inside its boundary and every group space around it. Keep 16px phone
gutters, 12px horizontal padding in form fields and 8px in inline editors. Allow at least 8px
around editable rows and dense cells for focus rings. Leave 6px between labels and fields,
8px between related controls and 24px between sections. Keep touch targets intact.

Give form fields and dropdowns a subtle flat fill, including empty fields. Omit resting underlines and shadows.
Keep inline editors, sort controls and editable table cells transparent until hover or focus.
Show a consistent chevron on dropdowns in both contexts.
Keep a visible label and a clear cue to where typing starts. Show read-only values as plain text.

Use the shared catalogue tokens for surfaces, corners and interaction states. Give hover a subtle tint
and focus a distinct ring. Preserve error text and the invalid edge during focus. Keep disabled controls
distinct from editable ones. Reserve persistent borders for validation, accessibility and controls whose
bounds would otherwise be unclear. Every action must remain discoverable without hover, in both themes,
with keyboard, touch and forced colours.

### Forms

- A data-entry label is 6 px above its field, in 14 px text and weight 500. Help or an error is below the field.
- An error has the bad colour and starts with a word, so colour is not the only signal.
- A long text box is at most 640 px wide. On a phone, each field uses the full width.
- On a touch screen, the text in a field is 16 px, because some phone browsers zoom in on smaller text.
- Let the person choose from names. Do not ask for an internal ID.
- Put short fields that belong together in one row, such as a name, a number and an email. When the space is narrow,
  they go one below the other. A long field, such as an address, has its own line.
- When explicit saving is required, use one Save for the form. Confirm consequential actions separately.
- A setup step shows its status and links to the editor. Keep validation and saving in that editor.
  A group within a long form may expand in place. A group without required fields shows a count or Optional.

### Rows, lists and status

**One task, one row**

Keep related labels, values, statuses and actions together in a single, horizontally aligned row.
Use catalogue tables and consistent columns to support scanning and comparison. Reveal secondary controls only when needed.
Stack elements only when space, readability or accessibility requires it.

Allocate space by content. Let names and descriptions grow. Keep dates, amounts and actions compact.
Size rows to the available container, including when a panel is open. Wrap related controls together
before they overlap. Keep values near their labels and use horizontal scrolling only inside a dense
comparison table. Preserve the reading width of long text.

Search authorised records regardless of list length. Use native selectors for simple fixed choices.
Keep the visible name and the submitted identifier together. A typed query alone is never a selection.
Preserve labels, keyboard operation, native fallback and server-side permission checks.

- People, files and fields are plain rows, not cards. Put the name first.
- A list shows its count beside the title. The search box is above the list.
- Use status words even when an icon or a semantic pill reinforces the meaning.
- The name opens the item. A read-only row may extend that target. Keep actions separate.
- When space is tight, move extra details below the name. Keep collapsed details and actions reachable.
- When a phone needs a stacked layout, a row shows the name, then the details, then the status, with an icon for its action. The column titles are
  hidden from view, not from a screen reader.
- Use a table to compare items that have the same facts, such as lawyers or people. Do not use one for a form, or for
  the facts of one thing.
- The status is at the right edge of a list or a setup step, before the actions. It has the same place in each list.
- **Edit** in a row opens the fields below that row. The form around the list still has one save.
- An empty list says what is missing and what makes it appear.

### Scrollable data tables

Use a scrollable data table when people compare values across rows and need the column headings to stay in view.
Keep simple lists and short label/value pairs in responsive rows. Give the identifying column a short, readable name.
Keep the most important value close to it. Preserve signs, currency, units and every displayed digit.

- Use a named, keyboard-focusable region. Only the table scrolls. Show an edge shadow in each direction with more columns.
- Keep the first column and header visible. Use a row heading for each item and column headings for the values.
- Centre headings by default. Align numeric values on the right with tabular figures. The caller formats the values and owns calculations and validation.
- Give each editable field a name that identifies both its row and its column. Keep it visible when tabbing or scrolling.
- Replace unavailable data with the appropriate empty, loading or error message. Do not put an empty scroller in the tab order.

The catalogue example uses `ui::data::table`. Services that supply their own HTML can use the same structure.
Inside `.data-frame`, put a `.data-scroll` region with `tabindex="0"` and a native `table.data-table`.
Label both from the same visible heading. Use `thead`, `tbody`, scoped headings and `.data-number` on numeric headings
and cells. A row has one cell per column. Never apply list rearrangement or whole-row navigation to an editable table.

### Type and icons

- The typeface is Geist, served by the app. The title is 24 px on a list and 20 px above an open item. Text is 14 or
  16 px, and small text is 12 px. A label has the size of the text and more weight. Titles use weight 600.
- Each surface serves Geist from its own server.
- Text grows to 200% without loss. The names in the phone bar stop at about 14 px, so that they do not overlap.
- Icons are our own paths: 24 by 24 units, a 1.6 stroke, round ends and no fill. Do not add an icon package or a font.

### Settings and messages

**One setting, one home**

Give each persistent setting one editing home for the person, firm, application or company it belongs to.
Other screens may show its current value and link directly to that editor. Onboarding shows progress and guides
people to the same editor. Keep personal preferences separate from firm policy and company permissions.

Use the shared application settings pattern for application-specific controls. Keep authorisation and validation
with the service that owns the setting. A temporary choice in a task must never silently change a saved preference.
During review, trace every way to change the same value, including installation, onboarding and in-task controls.

- A message has an icon, a tinted ground and no edge. Its four colours are good, info, warn and bad. It is in the
  workspace, below the header. It never covers the page, and a screen reader announces it.
- The first heading does not repeat the page title. Do not show a page that has no content yet.
- Use words that fit a mouse and a touch screen: "Choose a PDF", "Tap or click the page".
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
| **List:** the user looks for an item | As the person left it | None | Table with sort and filter | None |
| **Item:** the user works on an item | As the person left it | Task setup | The document or form | Tools for the open item |

The rail does not open or close by itself when the user goes from a list to an item. It stays
as the person left it, on every page, for the session.

### Three sizes

| Size | When | Rail | Panels |
| --- | --- | --- | --- |
| Phone | Up to 700 px wide, or up to 950 px wide and 500 px high (a phone on its side) | A bar at the bottom | One region at a time |
| Tablet | 701 to 1100 px wide | Starts closed | One side panel open at a time |
| Desktop | More than 1100 px wide | Starts open | Both can be open |

- The open rail is 240 px wide and the closed rail is 72 px. The left panel is 296 px. See decision 11 for right panel widths. An icon strip is 72 px and the
  workspace header is 64 px high.
- When the header is narrow, the title has its own row and the buttons go below it.
- A phone header uses short names: Setup, Fields, Save draft and Review. The two panel buttons are quiet.
- On a phone, a panel closes after a person adds a field, so that they see the new field.
- Tools on the right start closed. A panel that is part of the item, such as the text in Convert, starts open. On a
  phone it comes before the item, and a button in it shows the item. Up to 1400 px wide, the left panel then starts
  closed, so that the item has room.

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
  lists them.
- A handle with an arrow, halfway down the edge of the rail, opens and closes it. Only the rail has a handle, so nobody
  takes it for the control of a panel. It has the name Menu for a screen reader.
- The phone bar has five places: Home, Sign, Share, Record and More. More opens the full rail.
- Home is first, and app-wide Search is directly below it. Settings and Profile
  are at the bottom. Home also starts with the search box, because the phone bar has no place for Search.
- The Settings places are in the groups of the Settings page: Firm, Tools and Plan.
- Only Record has the microphone. Recordings is a list, so it has the list icon.
- The rail holds destinations, not actions.

### Plugins

Choose a placement for each distinct plugin entry:

| Placement | Use it when |
| --- | --- |
| A place in the rail | The plugin has its own work and lists |
| An app-wide tool in the right strip | People start it from any page, as they start Record |
| Inside another app | It helps with the open item of Sign, Share or Draft |
| No button | It works by itself, for example on new files |

- Sign and Share show **Plugins** only to a person who has a plugin for that app. The page asks after it opens, so a slow
  plugin service cannot delay it.
- A form plugin stays on the Plugins page. It does not get a place in the rail.
- A placement gives no access. An administrator still gives access to each person.
- The service of an app plugin can draw the panel of its tool. The panel loads after the page, and a change stays in the panel (ADR 0031).
- On a phone, app-wide plugin tools open from More. Record keeps its place in the bottom bar.
  While such a tool has a state, for example a running timer, a bar above the menu shows the state and opens the tool. The service of
  the app gives the text. The page keeps the same room below its contents, so the bar covers nothing at the end of a page.
- A plugin with no button works only after an administrator approves its files, its times and its destination.
- Today the manifest has Plugins, Sign, Share and Draft. The other placements come with the first plugin that needs them.
- **Plugins** is the list that a person can use. **Manage plugins** is the Settings page of the administrator.
  **External Plugins** is only the name of the licence module.

### Plugin pages

There are two kinds of plugin page. Linchpin draws the page of a **form plugin** from its manifest. An **`app` plugin**
draws its own pages, and uses the shell of the staff app. "Panel placement" applies to both.

What an `app` plugin puts in each region:

| Region | Contents | Not here |
| --- | --- | --- |
| Rail | The apps, in the same order as in the staff app, then the areas and views of the plugin below its name | Actions |
| Left panel | Setup that stays the same when another item opens. Most plugins have none | Links to other areas |
| Workspace | A list, or one item. The header has the name, the way back to the list and one main action | A second copy of a control from a panel |
| Right panel | The fields, files and actions of the open item. Each view has a short name and its own icon | Tools on a list page, or a tool that does not work |

What each state shows:

| State | What the person sees |
| --- | --- |
| First item of a session | The right panel is closed, and its strip shows one icon for each view |
| Next item | The panel is as the person left it |
| Empty | What is missing, and what makes it appear |
| Read only | The values without controls that cannot work, and the reason |
| Refused change | The panel opens at the view with the problem. The message is beside the form, and the typed values stay |
| Service not available | A message in the place of the content. The rail still works |

What each `app` plugin page needs:

- **The shared files:** `/app/shell.css` and `/app/shell.js`. Do not copy them. Use the theme tokens for each colour and size.
- **The regions:** `.app-rail`, `#main` and `.product-grid`, with the class names of the staff app.
- **The strip:** a page with a right panel also has `.tool-strip` with `.strip-item-tools`, after `#main`. Without it, a
  desktop has no control that opens the panel. Copy the markup of `tool_strip` in `services/app/src/router.rs`.
- **No scripts:** each form works without them.
- **Print:** hide the rail, the panels and the strips.

Before a release, look at a list, an item and a refused change on a desktop, a tablet and a phone, in light and dark.
Open and close each panel with the keyboard. Test with each shell that a supported staff app can have, because a firm can
update the plugin and the staff app at different times.

### Apps

| App | Rail, below the app name | Left: the task | Workspace: the item | Right: the open item |
| --- | --- | --- | --- | --- |
| Sign | New request, Drafts, Filed records | Tabs: Request (title, message, recipients, order) and Document (pages) | PDF | Field type, assigned recipient, selected field |
| Share | New share, Sent | One panel without tabs: files, message, link settings | File preview | None |
| Draft (proposed) | Documents | Tabs: Case (its documents, parties, court and lawyers, each in a group that opens in place) and Outline | Editor | To finish (missing values, other fields and suggested paragraphs), Versions, Research |
| Convert | None | Pages, each with its state | The original page. A Word file has only its text | The text of the open page |
| Recordings | None | None | The list of recordings; a transcript with playback replaces it | Record is an app-wide tool, with its consent |
| Settings | Sections | None | Form | None |
| Bookkeeping (example of a larger app) | Areas, with saved views below each | None | Bill or invoice | Fields and files |

### Supporting rules

- **Lists are for finding work.** Each row shows a readable name, state and date.
  Never use an internal ID as the name. Design and test lists with 200 items.
- **Review is a step, not a tab.** The workspace shows exactly what will go out.
  The panels stay visible and read-only. The final send or publish action is in
  the workspace header. A change to what will go out still invalidates the
  review. Each send needs its own review; there is no bulk send.
  Exception: in a workspace where staff read a conversation and write a reply in
  a side panel, Send stays in the panel with the reply. The workspace header then
  has no main action, so there is still one main action. The reply needs the same
  review before it goes out.
- **The workspace header has one main action.** Other actions are soft or quiet.
- **The right strip has two groups.** App-wide tools, such as Record and Assistant, are above the separator and stay the same everywhere. Tools for the
  open task or document, such as Fields, are below it. Show a tool only when it
  works.
- **No content means no panel.** Do not fill a side for symmetry.
- **An open panel has one close control,** the panel icon in its title row. A strip has no control of its own: each of
  its icons opens its view, and closes the panel when that view is open.
- **Closing an app-wide tool brings back the panel that it closed.** Another page or another panel does not.
- **The right panel has no row of tabs beside its strip,** because the strip already has each view. The title is the name
  of the open view. A phone has no strip, so there the panel shows the tabs.
- **A panel beside an open item has the panel ground.** Beside a list, it has the canvas ground.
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

[ADR 0026](docs/adr/linchpin/0026-draft-app-plugin.md), decisions 6 and 9, governs the
panels of Draft and how a document gets its case.

## Collection actions and conversations

Use a plus for adding an item, a minus for removing a row or association without deleting its record,
and a cross to clear a selection or dismiss a surface. Use the bin for deletion. Keep confirmations for
destructive actions and explicit wording for access, payment, posting and other consequential changes.
Put add at the collection and remove beside the affected item. Keep a short visible label for primary
or ambiguous actions. Icon-only controls need a specific accessible name, matching tooltip, visible
keyboard focus and a touch target that meets the catalogue rules. Never depend on hover alone.

Use a right-aligned, softly tinted question bubble and a left-aligned reply bubble with a subtle border.
Let long replies use the available width. Keep the speaker accessible and show names when identity
could be ambiguous. Keep citations with the answer. The host owns style, permissions and retention.
Keep model text inert and build links only from verified sources.

## Shared design decisions

These are the target behaviours for all applications. A design decision does not establish that a feature
is available. Use the catalogue for shared controls. The service that owns a record enforces access and validation.

### Editing and selection

1. **Horizontal layout.** Fit related fields on one row when readable. On a wide invoice, show client, matter,
   reference, date and due date together. Move both dates to the next row together when space runs short.
2. **Document editing.** Arrange editable fields where they appear on the finished document. Use catalogue
   controls and reveal internal accounting details on demand. Keep those details off the client copy.
3. **Search by meaning.** Make clients, matters, accounts, staff and models searchable even for a short list.
   Show identifying context such as matter number and name. Use compact selectors for fixed choices such as
   currency, tax treatment and status. Use switches or checkboxes for binary choices.
4. **Create in context.** Where permitted, offer creation from search results in the right panel. Reuse the
   record editor. On success select the new authorised record. On cancellation or failure preserve the original task.
5. **Editable surfaces.** Use flat filled forms, transparent inline and table editors, and visible dropdown
   chevrons. Show calculated and read-only values as text. Preserve visible focus and errors.
6. **Saving.** Autosave reversible drafts and preferences. Show Saving, Saved or Unable to save and retain failed
   edits for retry. Explicitly save firm policy, permissions and spending limits. Confirm posting and payments.
7. **Multiple selections.** Search choices, show removable names inline and collapse overflow into a count.
   Expand to review or remove all selections, including filtered ones. Keep short comparable permission lists visible.

### Tables and workspace

8. **Actions and alignment.** Centre headings by default. Left-align names and descriptions, right-align amounts,
   quantities and percentages with tabular numerals, and centre dates, statuses, checkboxes and actions.
   Open a record from its name. Show up to three frequent actions as catalogue icons with accessible names,
   tooltips and generous targets. Put the rest in an overflow menu. Identify and confirm destructive actions.
9. **Wide data.** Scroll comparison tables internally with sticky headings and a pinned identifier. Collapse
   secondary list details when needed. Reflow settings and administration rows. Never scroll the page sideways.
10. **Workspace width.** Let ledgers and tables use the available workspace. Size inputs by expected content,
    align settings in columns and preserve readable document lines. Reflow when a panel changes width.
11. **Right panel.** Show one resizable panel with an expanded view. Start around 360 px for creation, 400 px for
    Assistant, 480 px for Research and 520 px for detailed editing. Remember preferred widths by task. Preserve
    unfinished work on switching and restore workspace width on close.
12. **Desktop right rail.** Keep the rail visible independently of the panel. Group available global tools above
    a subtle separator and relevant contextual tools below it. Indicate the active tool. Respect installation and access.
13. **Activity widgets.** Time and Record show quiet state and elapsed time on the rail. One anchored popover
    provides immediate actions without replacing the panel. Keep private details out of the rail. Support keyboard
    activation, Escape and focus return. Reconcile state with the owning service. No floating or pinned widgets.
14. **Page header.** Align the title, count or contextual status on the left and actions on the right. Emphasise
    one primary action. Add a compact filter row only where useful.
15. **Filtering.** Search as the user types. Keep frequent filters inline, including searchable entities and compact
    date ranges. Reveal extra filters on demand. Use named icons, removable filter pills and Clear all. Restore
    the list state on return from a record.
16. **Pills.** Use restrained semantic tokens with explicit words for meaningful states. Use positive for paid,
    approved or connected, neutral for draft or pending, warning for attention and negative for overdue or failed.
    Make filter and selection pills visibly removable. Keep ordinary metadata and amounts as plain text.
17. **Labels.** Place labels above entry fields and beside settings values. In tables use visible column headings
    and accessible names that identify each control's row and column. Align baselines and avoid duplicate labels.

### Invoice design

18. **Identity.** Show a provisional next number on a draft. Assign a unique permanent number at issuance.
    Support firm format, prefix and starting sequence, authorised pre-issue overrides and an audit trail for
    overrides and voids. Preserve issued numbers.
19. **Inherited details.** Draw client name, billing contact, email and address from Register. Use matter number,
    description, responsible lawyer and agreed rates. Resolve terms and tax defaults from matter, then client,
    then firm. Include firm identity, address and HST registration, reference, invoice and due dates and currency.
    Allow invoice-only overrides and explicit draft refresh. Protect edits from silent replacement. Freeze the
    issued details and never write an override back to Register implicitly.
20. **Charges and totals.** Group professional fees and disbursements in one editable table. Import eligible
    unbilled Time entries or enter charges manually. Show date, description, lawyer where applicable, billing
    method, amount and a visible HST selector on every line. Hourly fees use hours and rate. Flat fees use
    one fee without hours. Show the disbursement amount directly. At the bottom put notes and payment instructions
    beside fees, disbursements, subtotal, discounts, HST by applicable treatment, total, payments, authorised
    trust applications and balance due. Only reflect trust already applied by a separately authorised transaction.
21. **Lifecycle.** Let the firm require approval. Keep document state (draft, pending approval, approved, issued,
    voided), delivery (unsent, sent, delivery failed) and payment (unpaid, partially paid, paid, overdue) distinct.
    Preserve partial payments when showing overdue balances. Keep issued content immutable. Correct through
    appropriate credit notes, reversals or replacement invoices.
