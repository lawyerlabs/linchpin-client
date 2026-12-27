# Live catalog of the staff app (stage 5 of the component catalog)

- `scripts/catalog.sh` serves the catalog on `http://127.0.0.1:4173`. It shows the shared parts and the Sign and Share
  workspaces in light, dark, tablet width and phone width.
- Each example comes from the function or the file that the app uses. It has synthetic data and needs no other service.
- It is for development only. The `catalog` feature is off by default, so a release does not contain it. The app has no
  address for it.
- Four groups have no example on the parts page: Draft needs its service, and scripts make the question dialog, the page
  tiles and the fields on a page. Their style rules are in the catalog.
- `scripts/test-catalog-browser.py` checks 18 views: no sideways scroll, no hidden part of a list, a contrast of 4.5:1
  for text, a height of 44 px for buttons on a touch screen, and a name for each button. It does not run in CI.
