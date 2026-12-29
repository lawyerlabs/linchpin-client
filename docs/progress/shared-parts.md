# Shared parts of the staff app (stage 3 of the component catalog)

- `router/ui.rs` makes every button, message, form field, empty list and list table. The pages had about 120 buttons
  written by hand, with 11 looks. Now there are five looks: main, soft, quiet, danger and icon.
- `Button` escapes its text and values, so a page cannot forget to.
- A message has one form with a tone (`good`, `info`, `warn`, `bad`), an icon and the correct ARIA role. A screen reader
  says a problem at once and other messages when it is ready.
- The style sheet does not give a look to `button[type="submit"]`. A button without a class is now plain, so a
  forgotten look is easy to see.
- Each settings page has one main button. The other actions are soft or quiet.
- `shell.js` and `capture-tool.js` each make their buttons in one function, `makeButton`.

Tests: unit tests in `router/ui.rs`. The page tests check a message by its tone and its words.
