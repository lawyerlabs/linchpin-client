# UX5B · Settings directory and personal preferences

The Settings rail link and the administrator's Profile shortcut open `/app/settings`.
The old `/app/admin` entry still checks the administrator role and renders the same directory without a redirect.
Email appears with firm details and people. The setup checklist and the application configuration pages have not moved.

My settings groups the available AI and recording links. An Assistant outage after admission leaves a retry link.
If access cannot be established, the directory omits the link. Opening it still checks the current session.
The old `#recordings` fragment points at My recordings. Search opens the editor directly.
A retention change still affects only the signed-in person's audio and can delete older audio immediately.

Integration tests compare both administrator entry points with Capture enabled, reject staff access to the alias,
exercise separate users and check AI outages and revoked access. The synthetic personal AI browser fixture also
enables Capture. At 1550, 900 and 390 CSS pixels the Chrome script checks keyboard entry, Back focus, the deletion
warning, alignment, save and reload, and the return to AI connections. It uses a simulated provider.
