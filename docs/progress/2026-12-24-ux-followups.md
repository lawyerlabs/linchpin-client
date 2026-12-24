# Staff PWA: UX follow-ups

The smaller findings from the UX review. The larger ones are in
`2026-12-24-unfinished-work.md`.

## Changed

- **Route to Send in Sign.** The main button is always the next step: **Save and
  review**, then **Send**. Save draft is a second choice. Review and Send still
  use a saved revision, and nothing is sent before Send.
- **Drafts in one click.** The closed rail shows the open app's places as text.
  This changes plan decision D2. Settings has too many places for the closed
  rail, and its page lists them. The phone bar still shows apps only.
- **Phone header.** The title has one row and the buttons share the next. The
  page controls are one row. The PDF starts higher.
- **Field labels** wrap to fill the box, and a tooltip has the full label.
- **Times** show in the person's own time zone. The page is sent in UTC, and
  UTC stays in the tooltip and shows without JavaScript.
- **My recordings** is above the firm sections in Settings.

## Limits

- On a phone narrower than about 380 px the header buttons use two rows.
- On a phone a field box is about 36 px wide, so a long label is still cut.
  Select the field to read its label.
- Screen readers and Windows browsers were not tested.
