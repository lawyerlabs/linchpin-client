# Staff PWA: unfinished work

Fixes from a review of the staff PWA after steps 1 to 8 of the panel placement
plan (#261).

## Changed

- **New request**, **New share** and the tasks on Home no longer reopen old work
  without a word. If the tab holds unfinished work, a dialog names it and offers
  Continue or Start new. Start new loads the page again, which clears all kept
  work, so the dialog names the other app's work too.
- A dot in the rail marks an app with unfinished work that is out of view. Home
  lists that work under **Continue**.
- A saved draft that does not open now shows "This draft is not open", with Try
  again and Go to Drafts. Before, the page looked like an empty new request and
  Save draft was on. The browser test expected that empty form; it now expects
  the new page.
- A second PDF no longer removes placed fields without a question. If the new
  file does not open, the first PDF and its fields come back.
- Search and the list filters match every word of the title, in any order.
- The selected rail item uses the theme's `text.on_selected` colour. In dark
  mode the old text was 4.45:1 on its background; 4.5:1 is the minimum.

Nothing new is stored. Titles of unfinished work stay in the tab's memory.

## Limits

- Opening a saved draft from Drafts or Search is still a page load, so the
  browser asks before it clears unfinished work.
- Screen readers and Windows browsers were not tested.
