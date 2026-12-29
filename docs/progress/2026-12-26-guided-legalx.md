# Optional LegalX backend in the guided setup

Issue: lawyerlabs/linchpin-ops#31. It uses the CanLII work of lawyerlabs/linchpin-client#341.

- `compose.legalx.yaml` adds the LegalX backend and its proxy to the guided setup. The file is in the pilot download, but no stack uses it until an operator selects it.
- The backend has only an internal network with its proxy. The proxy permits only `mcp.legalx.ca`.
- The plain-text key is in its own Docker volume in memory. It is not in a backup or a rollback copy.
- Setup makes the token, the certificate and the backend setting. It removes the setting when the file is not in the stack, because the plugin service does not start without the key folder.
- `rehearse_pilot_zip.py` adds and removes the backend in real containers. A small program takes the place of the private image.
- `rehearse_legalx.py` is the full run in a browser with the plugin itself and a synthetic LegalX server. CI does not run it.

Not tested: a real LegalX call from the guided setup. The test stack (`compose.dev.yaml`) does not have the backend.

Known limit, not changed here: Auth gives one session 32 tokens for the plugin pages in five minutes, then refuses. A page load
uses one or more tokens. After that, the pages say "Auth cannot be reached". Share and Sign end their oldest token instead.
The rehearsal signs in again to stay below the limit.
