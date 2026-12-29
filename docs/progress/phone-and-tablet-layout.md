# Phone and tablet layout of the staff app (stage 2 of the component catalog)

- Lists change with their own width. At 768 px, Sent hid 393 px and Filed records hid 179 px behind a sideways
  scroll. Now the details go under the name, and on a phone each item is a block with icon actions.
- All lists come from one function, `router/ui.rs` `table`. Each part has an explicit ARIA role, because a browser
  drops the meaning of a table when the style sheet lays it out as rows.
- The workspace header puts its buttons below the title when they do not fit beside it. On a phone the buttons are
  Setup, Fields, Save draft and Review.
- A phone on its side has the phone layout: up to 950 px wide and 500 px high. A tablet with its keyboard open does not.
- On a tablet, the rail starts closed. The choice of the person wins for the session.
- The names in the phone bar stop at about 14 px, so they do not overlap when the text size is 200%.
- The message of Sign stands below the header, not at the bottom. A page number that the header already shows is
  hidden from view, and a screen reader still says it.
- On a phone, the Fields panel closes after a person adds a field, and the new field comes into view.
- Text fields have 16 px text on a touch screen. Smaller text makes some phones enlarge the page. This was not tested
  on a real phone.

Tests: five new cases in `scripts/test-workspace-browser.py`, and unit tests in `router/ui.rs`. The browser scripts do
not run in CI.
