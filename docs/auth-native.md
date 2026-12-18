# Native staff sign-in

Issue #186 adds staff identity to Linchpin Sign on Linux. It does not grant Sign
or Share product permissions; Sign sending remains unavailable.

Use an HTTPS Auth origin reachable on the operator's private network. The
certificate must validate using the desktop's platform trust. Tailscale is one
possible network transport, not an identity or authorization source. Forwarding
headers never establish identity.

In Sign, expand **Request status**, enter the **Sign-in server address**, choose
**Connect server**, then **Sign in with browser**. Finish the existing email or
passkey sign-in in the system browser and approve the device. The return address
is an ephemeral literal loopback listener; an embedded browser is not used.
**Cancel sign-in** closes that listener. Invalid callbacks are ignored and shown
as feedback while the legitimate flow remains available.

The panel shows **Last verified as** because identity can change remotely.
**Check sign-in** performs a fresh service check. Starting Sign again checks the
saved credential. A disabled account and a remotely revoked device have distinct
errors. **Sign out** revokes this device and removes its protected credential;
if the server cannot be reached, an explicit error preserves the credential for
a later retry.

Linux requires an available, unlocked, persistent Secret Service collection.
Refresh credentials are stored there, never in plaintext files. The saved server
address and a non-secret rotation lock live under
`$XDG_STATE_HOME/linchpin-sign`, falling back to
`$HOME/.local/state/linchpin-sign`. Access tokens and callback proofs stay in
memory. Unsupported platforms or unavailable protected storage fail visibly.

The service issues one-use, 120-second authorization codes bound to the user,
state, exact return URI and S256 PKCE challenge. Device access lasts 10 minutes;
refresh rolls for 30 days within a 90-day family. Rotation permits a 30-second
retry only while the identical successor is unused. Other reuse revokes the
family. Browser account and administrator pages can revoke devices; disabling a
member revokes its devices and pending native codes in the same transaction.

Verification is recorded in [the #186 progress fragment](progress/auth-186-review.md)
and [the synthetic Linux run](progress/auth-186-native.json). This is not release,
live delivery, real screen-reader, Windows or macOS qualification. The native
client remains excluded from Sign's WASM library build.
