# Direct staff Chat integration

The app and its integration tests now use the workspace library revision and ordinary router modules. No second checkout or generated source tree is required. Follow the [pilot guide](chat-pilot.md) for the synthetic walkthrough.

The ordinary router leaves Chat unregistered. An operator can opt into the synthetic pilot with `LINCHPIN_CHAT_PILOT=1` at startup. This does not grant access to a model, source or saved conversation. Chat still checks the installation, staff session, entitlement and configured loopback provider. Disable by unsetting the flag and restarting. No existing records are deleted by that action.

For a code rollback, revert the router integration before reverting the library pin. The separate dependency audit fixes should remain in place.
