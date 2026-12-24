# Staff PWA: Keep unfinished work from any start page

Step 6 of the panel placement plan (#261). It implements ADR 0027.

## Changed

- Unfinished Share and Sign work stays in the tab when staff switch places,
  whichever page they opened first. Before, this worked only from Share.
- Signed-in pages supply the session tag. Each switch still fetches the
  allowlisted page without caching and rechecks access and the session.
- Drafts, Filed records, Sent, Search and list filters also keep the work.
- Share file previews are drawn on a canvas. The Share page therefore no longer
  needs a policy that allows object URLs for images, and every page has the same
  content security policy.
- `scripts/test-workspace-browser.py` tests the shell with stand-ins for the
  Share and Sign modules.

## Limits

- A Settings section or a plugin page opens with a normal page load. The browser
  asks before unfinished work is lost.
- An animated image shows its first frame. A preview is at most 2048 pixels on
  its longest side.
- A reload, sign-out or closed tab still clears the work.
- Screen readers and real Windows browsers were not tested.
