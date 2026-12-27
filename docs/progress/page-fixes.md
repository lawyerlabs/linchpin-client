# Page fixes of the staff app (stage 4 of the component catalog)

- An open panel has one close control, in its title row. The control in the right strip shows only when all panels are
  closed. It keeps its space, so the icons do not move.
- The Document tab of Sign does not have the "Page 0" and "Page 2" buttons. Each page tile has the same size, with or
  without its picture.
- The whole row opens the item in every list. The name stays the real link or button. In Draft, the title opens the item
  and the Open button is gone.
- A settings page does not repeat its title. The confirm pages have their own title, not "Admin".
- The Audit page is removed. It had no content. Add it again when there are records to show.
- The words are "Disable member", "Choose a PDF, or drop it here", "Choose files, or drop them here", and "tap or click
  the page".
- People, a member's page and "Page not found" now have the tools on the right, as other pages do.
- The size table has the real rail width, 72 px. The style sheet used 72 px, and the table had 48 px.

Tests: `test-workspace-browser.py` has a case for the close control and for the row. `test-sign-browser.py` compares the
tile sizes. The page tests check that `/app/admin/audit` is not found.
