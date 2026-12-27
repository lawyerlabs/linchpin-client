# First administrator link

Added `auth-server bootstrap-link` and the `/bootstrap` page: the first
administrator registers a passkey and signs in without mail. Added the explicit
`"email_delivery": "disabled"` setting, and the matching Docker Desktop setup
choice. Schema version 10 adds `bootstrap_links`; an older Auth binary refuses
the upgraded database. Design and limits: the ADR 0012 amendment.
