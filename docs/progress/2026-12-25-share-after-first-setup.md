# Share works after the first setup

## The guided setup publishes the app settings last

If a person started the stack before the first setup, the app could read its settings before setup
added Share. Share then stayed off until the app restarted, and setup did not tell the person.

A new installation now keeps the app settings in `app.json.pending`. Setup renames the file when all
settings are in it, as it already did for Auth. An interrupted setup continues with the same file.
An installation that is complete changes `app.json` in place, as before.

`rehearse_pilot_zip.py` starts the stack too early on purpose. It now also checks that the app has Share.

## Sent is empty before the first publication

Share makes a person's sender at their first publication. Until then, its list answers `not_available`.
**Sent** showed this as "This was not found, or it is not set up on this server". It now shows
"No sent shares yet." An answer 404 without that code is still an error.
