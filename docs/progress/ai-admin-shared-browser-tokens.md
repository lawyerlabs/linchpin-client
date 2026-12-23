# AI admin browser token alignment

The standalone Go console now embeds the same browser stylesheet as the staff
app, Auth, and Share. Its console-specific sheet owns layout while shared roles
set colors, typography, focus, control size, and radii. The local static preview
uses the same source file. This is presentation work on the local fixture under
ADR 0023, without changes to its identity or retirement plan.

Go tests passed for the admin module, including the stylesheet response.
Chromium at 320 CSS pixels rendered setup, sign-in, signed-in Settings, and
provider connections in both themes without horizontal overflow. A loopback
instance enrolled and signed in with a virtual passkey. No provider credentials
were entered and no provider calls were made.

The native theme test checks the shared CSS declarations mapped to native color
and size roles against their JSON values in both schemes. The check passed.
