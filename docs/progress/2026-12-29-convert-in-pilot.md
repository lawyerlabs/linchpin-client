# Convert: on in the guided setup

The guided setup now turns Convert on, in a new stack and in a stack from an earlier release. A value of `null` keeps
it off. A stack that does not use the guided setup does not change.

- `deploy/compose/desktop-setup.py` adds the `convert` block and keeps each other setting.
- `deploy/firm/Dockerfile` gives the module the path that the setup uses.
- `deploy/compose/DESKTOP.md` tells an administrator how to turn Convert off and on.

`scripts/test-convert-browser.py` passed with the programs and the module of the pilot image. The containers were
read-only and had no capabilities. In a run with a 1 GB limit, the app used 117 MiB at most. That run included a PDF of
200 pages and 28 MB.

Not tested: an update of a complete firm stack, a screen reader, a real phone, Safari and Firefox.
