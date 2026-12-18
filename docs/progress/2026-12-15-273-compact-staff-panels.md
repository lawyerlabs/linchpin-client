# #273 compact staff panels: focused browser evidence

The uncommitted panel slice in this worktree was checked with headless Chrome against the cached `staff-web` binary built after the current shell CSS and JS, the cached Share WASM, synthetic local Auth and an ephemeral test CA. No live service or credentials were used. The shell browser test now also asserts wide rail alignment and ordering, tooltip hover and departure, and the intermediate one-panel geometry and lack of horizontal overflow.

Command (artifacts stay outside Git):

```sh
PYTHONDONTWRITEBYTECODE=1 /mnt/seagate/romeshh/linchpin-sign-browser-venv/bin/python scripts/test-staff-workspace-shell.py \
  --auth "$HOME/.cache/verify-353.q7FO9LWJ/auth-server" \
  --staff-web "$HOME/.cache/staff-rails.UxNOBBcP/staff-web" \
  --share-module "$HOME/.cache/verify-353.q7FO9LWJ/share" \
  --chromium /usr/bin/google-chrome \
  --certutil /mnt/seagate/romeshh/linchpin-sign-browser-tools/extracted/usr/bin/certutil \
  --evidence "$HOME/.cache/staff-rails.UxNOBBcP/evidence"
```

Passed: 1440px collapsed rail tab alignment and left/centre/right ordering; hover, focus and Escape dismissal of the current Share context tooltip; collapse focus, direct Assistant reopen and selected-tab expand focus; 850px one-panel ordering and no horizontal overflow; 390px rails above preview in visual and document order, tooltip bounds and direct Workspace reopen focus. The same run passed its retained Share state, changed/missing session, shell keyboard and independent work-guard assertions. Matched screenshots and accessibility snapshots were captured and the three Share rail snapshots inspected in the evidence directory. `git diff --check` and Python compilation also passed.

This is a focused Share/browser check, not release qualification. The operator reported earlier mobile Chrome and Sign checks; they were not rerun here. No Windows/installed PWA, screen-reader, full workspace or fresh binary build was performed. ADR 0018 remains marked proposed in the repository; its adoption status needs separate confirmation. Settings, search, thumbnails and installer are outside this slice.
