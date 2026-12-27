# Staff PWA: Sign review step

Step 4 of the panel placement plan (#261). It builds on Share in the PR before it.

## Changed

- Save draft, Review request, Edit request, Send and Delete saved draft are in
  the workspace header. Only the actions for the current step show, with one
  main action at a time.
- Review is a step in the workspace, above the PDF. The setup and field tools
  stay in view and are read-only.
- The review shows title, message, order, recipients and field count first. The
  draft ID, PDF hash and field positions are in Technical details.
- Tools holds only field tools.
- The header stays in view while a long PDF scrolls. The status text stays at
  the bottom of the window.

The send rules did not change. Send still needs a current review of the saved
revision, a second destination check and one deliberate action.

## Limits

- Screen readers and real Windows browsers were not tested.
