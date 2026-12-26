# Share publication limits

- One publication is several requests, and the app takes a new `linchpin:share:staff` token for each. Auth now ends the oldest of the 32 live tokens of that session, as it does for the app session audience. It does not refuse the request. The limit, the lifetime and every check of a token are unchanged.
- The Share limits on uncommitted uploads are unchanged. They now answer `too_many_uploads` (429), not `too_large` (413).
- The browser cancels a failed publication when the person selects Change. The Sent page can delete one after a reload.
- Not changed: the Sign staff and Draft staff audiences still refuse the 33rd live token.
