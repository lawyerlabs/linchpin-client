# A browser test of the full staff stack

`deploy/compose/tests/rehearse_browser.py` installs a pilot download in real containers and uses it
in Chromium. The other browser tests each use one program or stand-ins. This one uses Auth, the app
and Share together, through the paths in `serve.json` and `share-serve.json`.

It covers the first administrator's link, passkeys, email codes, the passkey rule for new devices,
recovery codes, a disabled member, member roles, the Firm and Recording forms, a Share publication
that a recipient opens one time, and the limit of the free plan. It also checks that no link, code or
password is in the container logs.

It does not cover the licence forms, External Plugins, Draft or Sign, because the pilot stack has no
licensing service, plugin package, editor or Sign service. It does not test a real Tailscale device or
a real passkey. No workflow runs it yet.

`rehearse_pilot_zip.py` does the same as before. Its unpack step is now a function that both use.
